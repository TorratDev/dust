//! Nintendo DS slice of the unified Blood vs Rust benchmark lab.
//!
//! Workloads (bit-for-bit parity with `packages/ds/src/*.blood`):
//! 1. `ds_arm9_interp` (plus `ds_arm9_jit_ref` reference row using `Emu<Jit>`).
//! 2. `ds_soft2d_frame` (plus `ds_soft2d_frame_avx2` reference row on x86_64 AVX2).
//! 3. `ds_audio_mix_16ch` — NOTE: `dust_core::audio::Audio` internals are private,
//!    so both Blood and Rust execute the identical extracted DS DSP kernel from
//!    `core/src/audio/{audio.rs,channel.rs}` for pure bit-exact DSP parity.

use crate::common::{
    fnv1a_bytes, fnv1a_init, fnv1a_u16, fnv1a_u32, fnv1a_u64, percentiles_ns, BenchResult,
};
use core::cell::UnsafeCell;
use std::cell::RefCell;
use std::rc::Rc;
use dust_core::{
    audio,
    cpu::{interpreter::Interpreter, jit::Jit, Engine},
    ds_slot,
    emu::{Builder, Emu},
    flash::Flash,
    gpu::{
        engine_2d::{
            AffineBgIndex, BgControl, BgIndex, BrightnessControl, ColorEffectsControl, Control,
            Engine2d, EngineA, EngineB, Renderer as Renderer2d, Role,
        },
        engine_3d::{Polygon, RendererTx as Renderer3dTx, RenderingState, ScreenVertex},
        vram::Vram as GpuVram,
        Framebuffer, Scanline, SCREEN_HEIGHT, SCREEN_WIDTH,
    },
    rtc,
    spi::firmware,
    utils::{mem_prelude::*, zeroed_box, BoxedByteSlice, Bytes},
    Model, SaveContents,
};
use dust_soft_2d_base::{
    render::{bgs, effects, objs},
    rgb5_to_rgb6_64, BgObjPixel, Buffers, ObjPixel, RenderingData, Vram as SoftVram, WindowPixel,
};
use std::time::Instant;

// ---------------------------------------------------------------------------
// 1. DS ARM9 Interpreter (+ JIT reference)
// ---------------------------------------------------------------------------

const ARM9_SCRATCH_OFFSET: usize = 0x1000;
const ARM9_SCRATCH_WORDS: usize = 64;
const ARM9_SENTINEL_OFFSET: usize = 0x1100;
const ARM9_SENTINEL_VAL: u32 = 0xCAFE_BABE;

const ARM9_SUB_RUNS: usize = 10;
const ARM9_ITERS_PER_RUN: u32 = 10_000;
const ARM9_INIT_INSTRS: u64 = 9;
const ARM9_INSTRS_PER_ITER: u64 = 24; // 18 ARM + 6 Thumb
const ARM9_EPILOGUE_INSTRS: u64 = 2; // ldr r8; str r8 (stops at entering `b .`)
const ARM9_OPS_PER_RUN: u64 =
    ARM9_INIT_INSTRS + ARM9_ITERS_PER_RUN as u64 * ARM9_INSTRS_PER_ITER + ARM9_EPILOGUE_INSTRS;
const ARM9_TOTAL_OPS: u64 = ARM9_SUB_RUNS as u64 * ARM9_OPS_PER_RUN;
const ARM9_MAX_FRAMES_PER_RUN: usize = 200;

static ARM9_CODE: [u32; 40] = [
    // Init @ 0x00..0x20 (9 ARM instructions)
    0xE59F_0080, // ldr r0, [pc, #0x80]   -> 0x88 (seed A)
    0xE59F_1080, // ldr r1, [pc, #0x80]   -> 0x8C (seed B)
    0xE59F_2080, // ldr r2, [pc, #0x80]   -> 0x90 (iters)
    0xE3A0_3013, // mov r3, #19
    0xE59F_A07C, // ldr r10, [pc, #0x7C]  -> 0x94 (scratch base)
    0xE59F_B07C, // ldr r11, [pc, #0x7C]  -> 0x98 (Thumb helper | 1)
    0xE3A0_C000, // mov r12, #0
    0xE3A0_8007, // mov r8, #7
    0xE3A0_9000, // mov r9, #0
    // Hot loop @ 0x24..0x68 (18 ARM instructions)
    0xE080_4181, // add r4, r0, r1, lsl #3
    0xE041_52A0, // sub r5, r1, r0, lsr #5
    0xE024_61C5, // eor r6, r4, r5, asr #3
    0xE186_7080, // orr r7, r6, r0, lsl #1
    0xE007_4121, // and r4, r7, r1, lsr #2
    0xE000_0396, // mul r0, r6, r3
    0xE021_4597, // mla r1, r7, r5, r4
    0xE16F_6F10, // clz r6, r0
    0xE080_0006, // add r0, r0, r6
    0xE1A0_5086, // mov r5, r6, lsl #1
    0xE78A_0009, // str r0, [r10, r9]
    0xE79A_7009, // ldr r7, [r10, r9]
    0xE289_9004, // add r9, r9, #4
    0xE209_90FC, // and r9, r9, #0xFC
    0xE12F_FF3B, // blx r11
    0xE08C_C000, // add r12, r12, r0
    0xE252_2001, // subs r2, r2, #1
    0x1AFF_FFED, // bne 0x24
    // Epilogue @ 0x6C..0x74 (2 ARM instructions + halt)
    0xE59F_8028, // ldr r8, [pc, #0x28]   -> 0x9C (sentinel)
    0xE58A_8100, // str r8, [r10, #0x100] -> 0x0200_1100
    0xEAFF_FFFE, // b .
    // Thumb helper @ 0x78..0x83 (6 Thumb instructions)
    0x1B00_1840, // add r0, r0, r1; sub r0, r0, r4
    0x4068_00C5, // lsl r5, r0, #3; eor r0, r5
    0x4770_1C41, // add r1, r0, #1; bx lr
    0x0000_0000,
    // Literal pool @ 0x88..0x9F
    0x1234_5678,
    0x9E37_79B9,
    ARM9_ITERS_PER_RUN,
    0x0200_1000,
    0x0200_0079,
    ARM9_SENTINEL_VAL,
];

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
        _vram: &mut GpuVram,
    ) {
    }
    fn start_scanline(
        &mut self,
        _line: u8,
        _vcount: u8,
        _engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        _vram: &mut GpuVram,
    ) {
    }
    fn finish_scanline(
        &mut self,
        _line: u8,
        _vcount: u8,
        _engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        _vram: &mut GpuVram,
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

fn make_minimal_rom(arm9_code: &[u32]) -> Box<dyn ds_slot::rom::Contents> {
    let mut rom = vec![0u8; 128 * 1024];

    let arm9_off = 0x8000u32;
    let arm9_addr = 0x0200_0000u32;
    let arm9_size = (arm9_code.len() * 4).max(4) as u32;

    let arm7_off = 0x10000u32;
    let arm7_addr = 0x0230_0000u32;
    let arm7_size = 4u32;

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
    // ARM7 infinite self-branch
    rom[0x10000..0x10004].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());

    let mut boxed = BoxedByteSlice::new_zeroed(128 * 1024);
    boxed.copy_from_slice(&rom);
    Box::new(boxed)
}

fn build_emu<E: Engine>(engine: E) -> Emu<E> {
    let model = Model::Ds;
    let firmware = Flash::new(
        SaveContents::Existing(firmware::default(model)),
        firmware::id_for_model(model),
    )
    .ok()
    .unwrap();
    let rom = make_minimal_rom(&ARM9_CODE);
    let spi = ds_slot::spi::Empty::new().into();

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
    );
    builder.model = model;
    builder.direct_boot = true;
    builder.build(engine).ok().unwrap()
}

fn checksum_arm9_emu<E: Engine>(emu: &Emu<E>) -> u64 {
    let mut h = fnv1a_init();
    let regs = emu.arm9.regs();
    for r in 0..13 {
        h = fnv1a_u32(h, regs.gprs[r]);
    }
    let mem = emu.main_mem();
    for i in 0..ARM9_SCRATCH_WORDS {
        let w = mem.read_le::<u32>(ARM9_SCRATCH_OFFSET + i * 4);
        h = fnv1a_u32(h, w);
    }
    h
}

fn run_arm9_bench<E: Engine>(name: &'static str, make_engine: impl Fn() -> E) -> BenchResult {
    let mut samples = Vec::with_capacity(ARM9_SUB_RUNS);
    let mut total_ns = 0u64;
    let mut last_ck = 0u64;

    for _ in 0..ARM9_SUB_RUNS {
        let mut emu = build_emu(make_engine());
        let t0 = Instant::now();
        let mut finished = false;
        for _ in 0..ARM9_MAX_FRAMES_PER_RUN {
            emu.run();
            if emu.main_mem().read_le::<u32>(ARM9_SENTINEL_OFFSET) == ARM9_SENTINEL_VAL {
                finished = true;
                break;
            }
        }
        let dt = t0.elapsed().as_nanos() as u64;
        assert!(finished, "{name}: ARM9 benchmark did not hit completion sentinel");
        samples.push(dt);
        total_ns += dt;
        last_ck = checksum_arm9_emu(&emu);
    }

    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "ds",
        name,
        unit: "MIPS",
        ns: total_ns,
        ops: ARM9_TOTAL_OPS,
        p50_ns,
        p99_ns,
        checksum: last_ck,
    }
}

// ---------------------------------------------------------------------------
// 2. DS Engine A Mode 0 Software 2D (+ AVX2 reference)
// ---------------------------------------------------------------------------

const SOFT2D_FRAMES: usize = 200;
const SOFT2D_SUB_RUNS: usize = 10;
const SOFT2D_FRAMES_PER_RUN: usize = 20;
const SOFT2D_TOTAL_OPS: u64 =
    SOFT2D_FRAMES as u64 * SCREEN_WIDTH as u64 * SCREEN_HEIGHT as u64;

struct BenchBuffers {
    obj_window: UnsafeCell<[u8; SCREEN_WIDTH / 8]>,
    obj_scanline: UnsafeCell<Scanline<ObjPixel>>,
    window: UnsafeCell<Scanline<WindowPixel, { SCREEN_WIDTH + 7 }>>,
    bg_obj_scanline: UnsafeCell<Scanline<BgObjPixel>>,
}

impl BenchBuffers {
    fn new() -> Self {
        Self {
            obj_window: UnsafeCell::new([0; SCREEN_WIDTH / 8]),
            obj_scanline: UnsafeCell::new(Scanline([ObjPixel(0); SCREEN_WIDTH])),
            window: UnsafeCell::new(Scanline([WindowPixel(0x3F); SCREEN_WIDTH + 7])),
            bg_obj_scanline: UnsafeCell::new(Scanline([BgObjPixel(0); SCREEN_WIDTH])),
        }
    }
}

impl Buffers for BenchBuffers {
    unsafe fn obj_window(&self) -> &mut [u8; SCREEN_WIDTH / 8] {
        &mut *self.obj_window.get()
    }
    unsafe fn obj_scanline(&self) -> &mut Scanline<ObjPixel> {
        &mut *self.obj_scanline.get()
    }
    unsafe fn window(&self) -> &mut Scanline<WindowPixel, { SCREEN_WIDTH + 7 }> {
        &mut *self.window.get()
    }
    unsafe fn bg_obj_scanline(&self) -> &mut Scanline<BgObjPixel> {
        &mut *self.bg_obj_scanline.get()
    }
}

struct BenchRenderingData {
    control: Control,
    master_brightness_control: BrightnessControl,
    master_brightness_factor: u32,
    bg_control: [BgControl; 4],
    bg_priority: [u8; 4],
    bg_scroll: [[u16; 2]; 4],
    color_effects_control: ColorEffectsControl,
    blend_coeffs: (u8, u8),
}

impl RenderingData for BenchRenderingData {
    fn control(&self) -> Control {
        self.control
    }
    fn master_brightness_control(&self) -> BrightnessControl {
        self.master_brightness_control
    }
    fn master_brightness_factor(&self) -> u32 {
        self.master_brightness_factor
    }
    fn bg_control(&self, i: BgIndex) -> BgControl {
        self.bg_control[i.get() as usize]
    }
    fn bg_priority(&self, i: BgIndex) -> u8 {
        self.bg_priority[i.get() as usize]
    }
    fn bg_scroll(&self, i: BgIndex) -> [u16; 2] {
        self.bg_scroll[i.get() as usize]
    }
    fn affine_bg_x_incr(&self, _i: AffineBgIndex) -> [i16; 2] {
        [0, 0]
    }
    fn affine_bg_pos(&self, _i: AffineBgIndex) -> [i32; 2] {
        [0, 0]
    }
    fn increase_affine_bg_pos(&mut self, _i: AffineBgIndex) {}
    fn color_effects_control(&self) -> ColorEffectsControl {
        self.color_effects_control
    }
    fn blend_coeffs(&self) -> (u8, u8) {
        self.blend_coeffs
    }
    fn brightness_coeff(&self) -> u8 {
        0
    }
    fn engine_3d_enabled_in_frame(&self) -> bool {
        false
    }
}

struct BenchVram<R: Role, const BG_VRAM_LEN: usize, const OBJ_VRAM_LEN: usize> {
    bg: Box<Bytes<BG_VRAM_LEN>>,
    obj: Box<Bytes<OBJ_VRAM_LEN>>,
    bg_palette: Box<Bytes<0x206>>,
    obj_palette: Box<Bytes<0x206>>,
    bg_ext_palette: Box<Bytes<0x8006>>,
    obj_ext_palette: Box<Bytes<0x2006>>,
    oam: Box<Bytes<0x400>>,
    _marker: core::marker::PhantomData<R>,
}

impl<R: Role, const BG_VRAM_LEN: usize, const OBJ_VRAM_LEN: usize>
    BenchVram<R, BG_VRAM_LEN, OBJ_VRAM_LEN>
{
    fn new() -> Self {
        Self {
            bg: unsafe { Box::new_zeroed().assume_init() },
            obj: unsafe { Box::new_zeroed().assume_init() },
            bg_palette: unsafe { Box::new_zeroed().assume_init() },
            obj_palette: unsafe { Box::new_zeroed().assume_init() },
            bg_ext_palette: unsafe { Box::new_zeroed().assume_init() },
            obj_ext_palette: unsafe { Box::new_zeroed().assume_init() },
            oam: unsafe { Box::new_zeroed().assume_init() },
            _marker: core::marker::PhantomData,
        }
    }
}

impl<R: Role, const BG_VRAM_LEN: usize, const OBJ_VRAM_LEN: usize>
    SoftVram<R, BG_VRAM_LEN, OBJ_VRAM_LEN> for BenchVram<R, BG_VRAM_LEN, OBJ_VRAM_LEN>
{
    fn bg(&self) -> &Bytes<BG_VRAM_LEN> {
        &self.bg
    }
    fn obj(&self) -> &Bytes<OBJ_VRAM_LEN> {
        &self.obj
    }
    fn bg_palette(&self) -> &Bytes<0x206> {
        &self.bg_palette
    }
    fn obj_palette(&self) -> &Bytes<0x206> {
        &self.obj_palette
    }
    fn bg_ext_palette(&self) -> &Bytes<0x8006> {
        &self.bg_ext_palette
    }
    fn obj_ext_palette(&self) -> &Bytes<0x2006> {
        &self.obj_ext_palette
    }
    fn oam(&self) -> &Bytes<0x400> {
        &self.oam
    }
}

fn setup_soft2d_scene() -> (
    BenchVram<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>,
    BenchRenderingData,
) {
    let mut vram = BenchVram::<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>::new();

    // BG palette: entry 0 = backdrop 0x2463
    vram.bg_palette.write_le(0, 0x2463u16);
    for c in 1..256usize {
        let r = (c * 7 + 5) & 31;
        let g = (c * 11 + 13) & 31;
        let b = (c * 5 + 19) & 31;
        let col = (0x8000 | r | (g << 5) | (b << 10)) as u16;
        vram.bg_palette.write_le(c * 2, col);
    }

    // OBJ palette
    for c in 1..256usize {
        let r = (c * 13 + 3) & 31;
        let g = (c * 7 + 21) & 31;
        let b = (c * 9 + 11) & 31;
        let col = (0x8000 | r | (g << 5) | (b << 10)) as u16;
        vram.obj_palette.write_le(c * 2, col);
    }

    // BG0 4bpp tiles (32 tiles * 32 bytes @ 0x0000)
    for t in 0..32usize {
        for y in 0..8usize {
            for b in 0..4usize {
                let v0 = if (t + y + b * 2) & 3 == 0 {
                    0
                } else {
                    1 + ((t * 5 + y * 3 + b * 2) % 15)
                };
                let v1 = if (t + y + b * 2 + 1) & 3 == 0 {
                    0
                } else {
                    1 + ((t * 7 + y * 2 + b * 3) % 15)
                };
                vram.bg.write(t * 32 + y * 4 + b, (v0 | (v1 << 4)) as u8);
            }
        }
    }

    // BG1 8bpp tiles (32 tiles * 64 bytes @ 0x4000)
    for t in 0..32usize {
        for y in 0..8usize {
            for x in 0..8usize {
                let val = if (t + x + y) & 7 == 0 {
                    0
                } else {
                    1 + ((t * 17 + y * 9 + x * 5) % 255)
                };
                vram.bg.write(0x4000 + t * 64 + y * 8 + x, val as u8);
            }
        }
    }

    // BG0 map (32x32 @ 0x2000)
    for ty in 0..32usize {
        for tx in 0..32usize {
            let tile = if (tx + ty * 2) & 7 == 0 {
                0
            } else {
                (tx * 3 + ty * 5) & 31
            };
            let hflip = (tx & 1) << 10;
            let vflip = (ty & 1) << 11;
            let pal = ((tx + ty) & 15) << 12;
            vram.bg
                .write_le(0x2000 + (ty * 32 + tx) * 2, (tile | hflip | vflip | pal) as u16);
        }
    }

    // BG1 map (32x32 @ 0x3000)
    for ty in 0..32usize {
        for tx in 0..32usize {
            let tile = (tx * 7 + ty * 3) & 31;
            let hflip = ((tx >> 1) & 1) << 10;
            let vflip = ((ty >> 1) & 1) << 11;
            vram.bg
                .write_le(0x3000 + (ty * 32 + tx) * 2, (tile | hflip | vflip) as u16);
        }
    }

    // OBJ 4bpp tiles (16 tiles * 32 bytes @ 0x0000)
    for t in 0..16usize {
        for y in 0..8usize {
            for b in 0..4usize {
                let v0 = if (t + y + b) & 3 == 0 {
                    0
                } else {
                    1 + ((t * 3 + y * 5 + b * 7) % 15)
                };
                let v1 = if (t + y + b + 2) & 3 == 0 {
                    0
                } else {
                    1 + ((t * 11 + y * 2 + b * 3) % 15)
                };
                vram.obj.write(t * 32 + y * 4 + b, (v0 | (v1 << 4)) as u8);
            }
        }
    }

    // 16 active 8x8 4bpp OBJs, remaining 112 disabled (attr0 = 0x0200)
    for i in 0..16usize {
        let off = i * 8;
        let y = (i * 11 + 7) % 180;
        let x = (i * 15 + 13) % 244;
        let mode = if i & 1 == 0 { 0 } else { 1 };
        let attr0 = (y | (mode << 10)) as u16;
        let xflip = (i & 2) << 11;
        let yflip = (i & 4) << 11;
        let attr1 = (x | xflip | yflip) as u16;
        let prio = i % 3;
        let pal = i & 15;
        let attr2 = (i | (prio << 10) | (pal << 12)) as u16;
        vram.oam.write_le(off, attr0);
        vram.oam.write_le(off + 2, attr1);
        vram.oam.write_le(off + 4, attr2);
    }
    for i in 16..128usize {
        vram.oam.write_le(i * 8, 0x0200u16);
    }

    let data = BenchRenderingData {
        control: Control(0)
            .with_bg_mode(0)
            .with_obj_tile_1d_mapping(true)
            .with_bg0_enabled(true)
            .with_bg1_enabled(true)
            .with_objs_enabled(true),
        master_brightness_control: BrightnessControl(0),
        master_brightness_factor: 0,
        bg_control: [
            BgControl(0x0401), // BG0: prio 1, 4bpp, tile 0x0000, map 0x2000
            BgControl(0x0686), // BG1: prio 2, 8bpp, tile 0x4000, map 0x3000
            BgControl(0),
            BgControl(0),
        ],
        bg_priority: [1, 2, 4, 4],
        bg_scroll: [[0; 2]; 4],
        color_effects_control: ColorEffectsControl(0)
            .with_target_1_mask((1 << 0) | (1 << 4))
            .with_color_effect(1)
            .with_target_2_mask((1 << 1) | (1 << 5)),
        blend_coeffs: (10, 8),
    };

    (vram, data)
}

fn render_soft2d_frame(
    buffers: &BenchBuffers,
    data: &mut BenchRenderingData,
    vram: &BenchVram<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>,
    fb: &mut [u32; SCREEN_WIDTH * SCREEN_HEIGHT],
    frame: usize,
    use_avx2: bool,
) {
    data.bg_scroll[0] = [((frame * 3) & 0x1FF) as u16, ((frame * 2) & 0xFF) as u16];
    data.bg_scroll[1] = [(frame & 0x1FF) as u16, ((frame * 3) & 0xFF) as u16];

    let phase = frame % 34;
    let (b_mode, b_factor) = if phase < 17 {
        (1u8, phase as u32)
    } else {
        (2u8, (phase - 17) as u32)
    };
    data.master_brightness_control = BrightnessControl(0)
        .with_mode(b_mode)
        .with_factor(b_factor as u8);
    data.master_brightness_factor = b_factor;

    let backdrop = vram.bg_palette.read_le::<u16>(0);
    let backdrop_pixel = BgObjPixel(rgb5_to_rgb6_64(backdrop)).with_color_effects_mask(1 << 5);
    let mut out_scanline = Scanline([0u32; SCREEN_WIDTH]);

    for vcount in 0..SCREEN_HEIGHT {
        unsafe {
            buffers.bg_obj_scanline().0.fill(backdrop_pixel);
        }
        objs::prerender_objs::<EngineA, _, _, _, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>(
            buffers,
            vcount as u8,
            data,
            vram,
        );
        if use_avx2 {
            #[cfg(target_arch = "x86_64")]
            unsafe {
                bgs::avx2::render_scanline_bgs_and_objs::<
                    EngineA,
                    _,
                    _,
                    _,
                    { EngineA::BG_VRAM_LEN },
                    { EngineA::OBJ_VRAM_LEN },
                    0,
                >(buffers, vcount as u8, data, vram, None);
                effects::avx2::apply_color_effects::<_, _, 1>(buffers, data);
            }
        } else {
            bgs::all::render_scanline_bgs_and_objs::<
                EngineA,
                _,
                _,
                _,
                { EngineA::BG_VRAM_LEN },
                { EngineA::OBJ_VRAM_LEN },
                0,
            >(buffers, vcount as u8, data, vram, None);
            effects::all::apply_color_effects::<_, _, 1>(buffers, data);
        }

        let scanline = unsafe { &buffers.bg_obj_scanline().0 };
        for i in 0..SCREEN_WIDTH {
            out_scanline.0[i] = scanline[i].rgb();
        }
        if use_avx2 {
            #[cfg(target_arch = "x86_64")]
            unsafe {
                effects::avx2::apply_brightness(&mut out_scanline, data);
            }
        } else {
            effects::all::apply_brightness(&mut out_scanline, data);
        }

        let row_off = vcount * SCREEN_WIDTH;
        fb[row_off..row_off + SCREEN_WIDTH].copy_from_slice(&out_scanline.0);
    }
}

fn run_soft2d_bench(name: &'static str, use_avx2: bool) -> BenchResult {
    let buffers = BenchBuffers::new();
    let (vram, mut data) = setup_soft2d_scene();
    let mut fb = vec![0u32; SCREEN_WIDTH * SCREEN_HEIGHT];
    let fb_arr: &mut [u32; SCREEN_WIDTH * SCREEN_HEIGHT] = (&mut fb[..]).try_into().unwrap();

    let mut samples = Vec::with_capacity(SOFT2D_SUB_RUNS);
    let mut total_ns = 0u64;

    for r in 0..SOFT2D_SUB_RUNS {
        let start_f = r * SOFT2D_FRAMES_PER_RUN;
        let t0 = Instant::now();
        for df in 0..SOFT2D_FRAMES_PER_RUN {
            render_soft2d_frame(&buffers, &mut data, &vram, fb_arr, start_f + df, use_avx2);
        }
        let dt = t0.elapsed().as_nanos() as u64;
        samples.push(dt);
        total_ns += dt;
    }

    let mut h = fnv1a_init();
    for &px in fb_arr.iter() {
        h = fnv1a_u32(h, px);
    }
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);

    BenchResult {
        console: "ds",
        name,
        unit: "Mpx/s",
        ns: total_ns,
        ops: SOFT2D_TOTAL_OPS,
        p50_ns,
        p99_ns,
        checksum: h,
    }
}

// ---------------------------------------------------------------------------
// 3. DS 16-channel Audio DSP Mixer
//    Extracted verbatim from `core/src/audio/{audio.rs,channel.rs}` because
//    `dust_core::audio::Audio` internals are private.
// ---------------------------------------------------------------------------

const AUDIO_SAMPLES: usize = 65_536;
const AUDIO_CHUNKS: usize = 16;
const AUDIO_CHUNK_SAMPLES: usize = 4_096;

const FMT_PCM8: u8 = 0;
const FMT_PCM16: u8 = 1;
const FMT_ADPCM: u8 = 2;
const FMT_PSG_WAVE: u8 = 3;
const FMT_PSG_NOISE: u8 = 4;

static ADPCM_INDEX_TABLE: [i8; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

static ADPCM_TABLE: [u16; 89] = [
    0x0007, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D, 0x000E, 0x0010, 0x0011, 0x0013, 0x0015,
    0x0017, 0x0019, 0x001C, 0x001F, 0x0022, 0x0025, 0x0029, 0x002D, 0x0032, 0x0037, 0x003C, 0x0042,
    0x0049, 0x0050, 0x0058, 0x0061, 0x006B, 0x0076, 0x0082, 0x008F, 0x009D, 0x00AD, 0x00BE, 0x00D1,
    0x00E6, 0x00FD, 0x0117, 0x0133, 0x0151, 0x0173, 0x0198, 0x01C1, 0x01EE, 0x0220, 0x0256, 0x0292,
    0x02D4, 0x031C, 0x036C, 0x03C3, 0x0424, 0x048E, 0x0502, 0x0583, 0x0610, 0x06AB, 0x0756, 0x0812,
    0x08E0, 0x09C3, 0x0ABD, 0x0BD0, 0x0CFF, 0x0E4C, 0x0FBA, 0x114C, 0x1307, 0x14EE, 0x1706, 0x1954,
    0x1BDC, 0x1EA5, 0x21B6, 0x2515, 0x28CA, 0x2CDF, 0x315B, 0x364B, 0x3BB9, 0x41B2, 0x4844, 0x4F7E,
    0x5771, 0x602F, 0x69CE, 0x7462, 0x7FFF,
];

#[rustfmt::skip]
static PSG_TABLE: [i16; 64] = [
    -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF, -0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,  0x7FFF,
    -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF, -0x7FFF,
];

#[derive(Clone, Copy)]
struct AudioChannel {
    fmt: u8,
    volume: i32,
    volume_shift: u32,
    pan: i64,
    psg_duty: usize,
    timer_reload: u32,
    timer_counter: u32,
    cur_sample_index: i32,
    cur_src_off: usize,
    total_size: usize,
    total_samples: i32,
    loop_start_sample_index: i32,
    last_sample: i16,
    adpcm_value: i16,
    loop_start_adpcm_value: i16,
    adpcm_index: i32,
    loop_start_adpcm_index: i32,
    adpcm_byte: u8,
    noise_lfsr: u16,
}

struct AudioMixer {
    channels: [AudioChannel; 16],
    pcm_ram: Vec<u8>,
    master_volume: i64,
    bias: i64,
}

impl AudioMixer {
    fn new() -> Self {
        let mut pcm_ram = vec![0u8; 16 * 512];
        let mut channels = Vec::with_capacity(16);

        for ch in 0..16usize {
            let base = ch * 512;
            for i in 0..512usize {
                pcm_ram[base + i] = ((i * 37 + ch * 73 + (i >> 3) * 19) ^ 0x5A) as u8;
            }

            let fmt = if ch < 3 {
                FMT_PCM8
            } else if ch < 5 {
                FMT_PCM16
            } else if ch < 8 {
                FMT_ADPCM
            } else if ch < 14 {
                FMT_PSG_WAVE
            } else {
                FMT_PSG_NOISE
            };

            if fmt == FMT_ADPCM {
                let init_val = ((ch as i32 - 6) * 2048) as u32 & 0xFFFF;
                let init_idx = ((ch - 5) * 12) as u32;
                let header = init_val | (init_idx << 16);
                pcm_ram[base..base + 4].copy_from_slice(&header.to_le_bytes());
            }

            let vol_raw = if ch == 0 { 127 } else { 70 + (ch as i32 * 3) };
            let volume = if vol_raw == 127 { 128 } else { vol_raw };
            let volume_shift = [4u32, 3, 2, 0][ch & 3];
            let pan_raw = if ch == 15 { 127 } else { ch as i64 * 8 };
            let pan = if pan_raw == 127 { 128 } else { pan_raw };
            let timer_reload = (0xFC00 + ch * 0x0028) as u32;
            let psg_duty = if (8..14).contains(&ch) { ch - 8 } else { 0 };

            let total_size = if fmt == FMT_PCM16 { 512 } else { 256 };
            let total_samples = if fmt == FMT_ADPCM { 512 } else { 256 };
            let loop_start_sample_index = match fmt {
                FMT_PCM16 => 2,
                FMT_ADPCM => 8,
                _ => 4,
            };
            let cur_sample_index = if fmt == FMT_PSG_WAVE || fmt == FMT_PSG_NOISE {
                -1
            } else {
                -3
            };

            channels.push(AudioChannel {
                fmt,
                volume,
                volume_shift,
                pan,
                psg_duty,
                timer_reload,
                timer_counter: timer_reload,
                cur_sample_index,
                cur_src_off: 0,
                total_size,
                total_samples,
                loop_start_sample_index,
                last_sample: 0,
                adpcm_value: 0,
                loop_start_adpcm_value: 0,
                adpcm_index: 0,
                loop_start_adpcm_index: 0,
                adpcm_byte: 0,
                noise_lfsr: 0x7FFF,
            });
        }

        Self {
            channels: channels.try_into().ok().unwrap(),
            pcm_ram,
            master_volume: 128,
            bias: 0x200,
        }
    }

    #[inline]
    fn step_channel(c: &mut AudioChannel, pcm_ram: &[u8], base: usize) {
        match c.fmt {
            FMT_PCM8 => {
                c.cur_sample_index += 1;
                if c.cur_sample_index < 0 {
                    if c.cur_sample_index >= -1 {
                        c.last_sample = 0;
                    }
                    return;
                }
                if c.cur_sample_index >= c.total_samples {
                    c.cur_sample_index = c.loop_start_sample_index;
                }
                let sample = pcm_ram[base + c.cur_src_off] as i8;
                c.cur_src_off += 1;
                if c.cur_src_off >= c.total_size {
                    c.cur_src_off = 4;
                }
                c.last_sample = (sample as i16) << 8;
            }
            FMT_PCM16 => {
                c.cur_sample_index += 1;
                if c.cur_sample_index < 0 {
                    if c.cur_sample_index >= -1 {
                        c.last_sample = 0;
                    }
                    return;
                }
                if c.cur_sample_index >= c.total_samples {
                    c.cur_sample_index = c.loop_start_sample_index;
                }
                let lo = pcm_ram[base + c.cur_src_off] as u16;
                let hi = pcm_ram[base + c.cur_src_off + 1] as u16;
                c.cur_src_off += 2;
                if c.cur_src_off >= c.total_size {
                    c.cur_src_off = 4;
                }
                c.last_sample = (lo | (hi << 8)) as i16;
            }
            FMT_ADPCM => {
                c.cur_sample_index += 1;
                if c.cur_sample_index < 8 {
                    if c.cur_sample_index >= -1 {
                        c.last_sample = 0;
                    }
                    if c.cur_sample_index == 0 {
                        let header = u32::from_le_bytes([
                            pcm_ram[base],
                            pcm_ram[base + 1],
                            pcm_ram[base + 2],
                            pcm_ram[base + 3],
                        ]);
                        c.adpcm_value = (header as i16).max(-0x7FFF);
                        c.adpcm_index = ((header >> 16) as u8).min(88) as i32;
                        c.loop_start_adpcm_value = c.adpcm_value;
                        c.loop_start_adpcm_index = c.adpcm_index;
                        c.cur_src_off = 4;
                    }
                    return;
                }
                if c.cur_sample_index >= c.total_samples {
                    c.cur_sample_index = c.loop_start_sample_index;
                    c.adpcm_value = c.loop_start_adpcm_value;
                    c.adpcm_index = c.loop_start_adpcm_index;
                    c.last_sample = c.adpcm_value;
                    c.adpcm_byte = pcm_ram[base + 4];
                    c.cur_src_off = 5;
                    return;
                }
                let nibble = if c.cur_sample_index & 1 == 0 {
                    c.adpcm_byte = pcm_ram[base + c.cur_src_off];
                    c.cur_src_off += 1;
                    c.adpcm_byte & 0xF
                } else {
                    c.adpcm_byte >> 4
                };
                let table_entry = ADPCM_TABLE[c.adpcm_index as usize] as u32;
                let mut diff = table_entry >> 3;
                if nibble & 1 != 0 {
                    diff += table_entry >> 2;
                }
                if nibble & 2 != 0 {
                    diff += table_entry >> 1;
                }
                if nibble & 4 != 0 {
                    diff += table_entry;
                }
                c.adpcm_value = if nibble & 8 == 0 {
                    (c.adpcm_value as i32 + diff as i32).min(0x7FFF)
                } else {
                    (c.adpcm_value as i32 - diff as i32).max(-0x7FFF)
                } as i16;
                c.adpcm_index = (c.adpcm_index + ADPCM_INDEX_TABLE[(nibble & 7) as usize] as i32)
                    .clamp(0, 88);
                if c.cur_sample_index == c.loop_start_sample_index {
                    c.loop_start_adpcm_value = c.adpcm_value;
                    c.loop_start_adpcm_index = c.adpcm_index;
                }
                c.last_sample = c.adpcm_value;
            }
            FMT_PSG_WAVE => {
                c.cur_sample_index += 1;
                let idx = (c.psg_duty << 3) | (c.cur_sample_index as usize & 7);
                c.last_sample = PSG_TABLE[idx];
            }
            _ => {
                if c.noise_lfsr & 1 == 0 {
                    c.noise_lfsr >>= 1;
                    c.last_sample = 0x7FFF;
                } else {
                    c.noise_lfsr = (c.noise_lfsr >> 1) ^ 0x6000;
                    c.last_sample = -0x7FFF;
                }
            }
        }
    }

    fn mix_chunk(&mut self, count: usize, mut hash: u64) -> u64 {
        for _ in 0..count {
            let mut mix_l = 0i64;
            let mut mix_r = 0i64;
            for ch in 0..16usize {
                let c = &mut self.channels[ch];
                let mut tc = c.timer_counter + 512;
                let base = ch * 512;
                while tc >> 16 != 0 {
                    tc = tc - 65536 + c.timer_reload;
                    Self::step_channel(c, &self.pcm_ram, base);
                }
                c.timer_counter = tc;

                let raw = ((c.last_sample as i32) << c.volume_shift) * c.volume;
                let s64 = raw as i64;
                let r_vol = c.pan;
                let l_vol = 128 - r_vol;
                mix_l += (s64 * l_vol) >> 10;
                mix_r += (s64 * r_vol) >> 10;
            }
            let l = (((mix_l * self.master_volume) >> 21) + self.bias).clamp(0, 0x3FF) as u16;
            let r = (((mix_r * self.master_volume) >> 21) + self.bias).clamp(0, 0x3FF) as u16;
            hash = fnv1a_u16(hash, l);
            hash = fnv1a_u16(hash, r);
        }
        hash
    }
}

fn run_audio_bench() -> BenchResult {
    let mut mixer = AudioMixer::new();
    let mut samples = Vec::with_capacity(AUDIO_CHUNKS);
    let mut total_ns = 0u64;
    let mut ck = fnv1a_init();

    for _ in 0..AUDIO_CHUNKS {
        let t0 = Instant::now();
        ck = mixer.mix_chunk(AUDIO_CHUNK_SAMPLES, ck);
        let dt = t0.elapsed().as_nanos() as u64;
        samples.push(dt);
        total_ns += dt;
    }

    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "ds",
        name: "ds_audio_mix_16ch",
        unit: "Msamp/s",
        ns: total_ns,
        ops: AUDIO_SAMPLES as u64,
        p50_ns,
        p99_ns,
        checksum: ck,
    }
}

// ---------------------------------------------------------------------------
// Entrypoints
// ---------------------------------------------------------------------------

pub fn run_ds_benches() -> Vec<BenchResult> {
    let mut results = Vec::with_capacity(5);

    // 1. ARM9 Interpreter (+ JIT reference with identical checksum check)
    let arm_interp = run_arm9_bench("ds_arm9_interp", || Interpreter);
    let arm_jit = run_arm9_bench("ds_arm9_jit_ref", || Jit);
    assert_eq!(
        arm_interp.checksum, arm_jit.checksum,
        "ARM9 Interpreter vs JIT checksum mismatch"
    );
    results.push(arm_interp);
    results.push(arm_jit);

    // 2. Soft 2D Engine A Mode 0 (+ AVX2 reference with identical checksum check)
    let soft_scalar = run_soft2d_bench("ds_soft2d_frame", false);
    let scalar_ck = soft_scalar.checksum;
    results.push(soft_scalar);

    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        let soft_avx2 = run_soft2d_bench("ds_soft2d_frame_avx2", true);
        assert_eq!(
            scalar_ck, soft_avx2.checksum,
            "soft2d scalar vs AVX2 checksum mismatch"
        );
        results.push(soft_avx2);
    }

    // 3. 16-channel DS audio DSP mixer
    results.push(run_audio_bench());

    results
}

#[allow(dead_code)]
pub fn run_all() -> Vec<BenchResult> {
    run_ds_benches()
}

// ---------------------------------------------------------------------------
// 4. Full Headless DS E2E (60 frames, matching tools/fetch_test_rom.sh)
// ---------------------------------------------------------------------------

pub const DS_E2E_FRAMES: usize = 60;

mod soft3d {
    use super::*;
    use std::{
        hint,
        sync::{
            atomic::{AtomicBool, AtomicU8, Ordering},
            Arc,
        },
        thread,
    };

    struct SharedData {
        rendering_data: Box<UnsafeCell<dust_soft_3d::RenderingData>>,
        scanline_buffer: Box<UnsafeCell<[Scanline<u32>; SCREEN_HEIGHT]>>,
        processing_scanline: AtomicU8,
        stopped: AtomicBool,
    }

    unsafe impl Sync for SharedData {}

    pub struct Tx {
        shared_data: Arc<SharedData>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Tx {
        fn wait_for_frame_end(&self) {
            while {
                let processing_scanline = self.shared_data.processing_scanline.load(Ordering::Acquire);
                processing_scanline == u8::MAX || processing_scanline < SCREEN_HEIGHT as u8
            } {
                hint::spin_loop();
            }
        }
    }

    impl Renderer3dTx for Tx {
        fn set_capture_enabled(&mut self, _capture_enabled: bool) {}

        fn swap_buffers(
            &mut self,
            vert_ram: &[ScreenVertex],
            poly_ram: &[Polygon],
            state: &RenderingState,
        ) {
            self.wait_for_frame_end();
            unsafe { &mut *self.shared_data.rendering_data.get() }
                .prepare(vert_ram, poly_ram, state);
        }

        fn repeat_last_frame(&mut self, state: &RenderingState) {
            self.wait_for_frame_end();
            unsafe { &mut *self.shared_data.rendering_data.get() }
                .repeat_last_frame(state);
        }

        fn start_rendering(
            &mut self,
            texture: &Bytes<0x8_0000>,
            tex_pal: &Bytes<0x1_8000>,
            state: &RenderingState,
        ) {
            unsafe { &mut *self.shared_data.rendering_data.get() }
                .copy_vram(texture, tex_pal, state);
            self.shared_data
                .processing_scanline
                .store(u8::MAX, Ordering::Release);
            self.thread.as_ref().unwrap().thread().unpark();
        }

        fn skip_rendering(&mut self) {}
    }

    impl Drop for Tx {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                self.shared_data.stopped.store(true, Ordering::Relaxed);
                thread.thread().unpark();
                let _ = thread.join();
                self.shared_data
                    .processing_scanline
                    .store(SCREEN_HEIGHT as u8, Ordering::Relaxed);
            }
        }
    }

    pub struct Rx {
        next_scanline: u8,
        shared_data: Arc<SharedData>,
    }

    impl Rx {
        fn wait_for_line(&self, line: u8) {
            while {
                let processing_scanline = self.shared_data.processing_scanline.load(Ordering::Acquire);
                processing_scanline == u8::MAX || processing_scanline <= line
            } {
                hint::spin_loop();
            }
        }
    }

    impl dust_core::gpu::engine_3d::SoftRendererRx for Rx {
        fn start_frame(&mut self) {
            self.next_scanline = 0;
        }

        fn read_scanline(&mut self) -> &Scanline<u32> {
            self.wait_for_line(self.next_scanline);
            let result = unsafe {
                &(&*self.shared_data.scanline_buffer.get())[self.next_scanline as usize]
            };
            self.next_scanline += 1;
            result
        }

        fn skip_scanline(&mut self) {
            self.next_scanline += 1;
        }
    }

    pub fn init() -> (Tx, Rx) {
        let shared_data = Arc::new(unsafe {
            SharedData {
                rendering_data: Box::new_zeroed().assume_init(),
                scanline_buffer: Box::new_zeroed().assume_init(),
                processing_scanline: AtomicU8::new(SCREEN_HEIGHT as u8),
                stopped: AtomicBool::new(false),
            }
        });
        let rx = Rx {
            next_scanline: 0,
            shared_data: Arc::clone(&shared_data),
        };
        (
            Tx {
                shared_data: Arc::clone(&shared_data),
                thread: Some(
                    thread::Builder::new()
                        .name("3D rendering".to_owned())
                        .spawn(move || {
                            let mut raw_renderer = dust_soft_3d::Renderer::new();
                            loop {
                                if shared_data.stopped.load(Ordering::Relaxed) {
                                    return;
                                }
                                if shared_data
                                    .processing_scanline
                                    .compare_exchange(u8::MAX, 0, Ordering::Acquire, Ordering::Acquire)
                                    .is_ok()
                                {
                                    let rendering_data = unsafe { &*shared_data.rendering_data.get() };
                                    raw_renderer.start_frame(rendering_data);
                                    raw_renderer.render_line(0, rendering_data);
                                    for y in 0..192 {
                                        let scanline = &mut unsafe { &mut *shared_data.scanline_buffer.get() }
                                            [y as usize];
                                        if y < 191 {
                                            raw_renderer.render_line(y + 1, rendering_data);
                                        }
                                        raw_renderer.postprocess_line(y, scanline, rendering_data);
                                        let _ = shared_data.processing_scanline.compare_exchange(
                                            y,
                                            y + 1,
                                            Ordering::Release,
                                            Ordering::Relaxed,
                                        );
                                    }
                                } else {
                                    thread::park();
                                }
                            }
                        })
                        .expect("couldn't spawn 3D rendering thread"),
                ),
            },
            rx,
        )
    }
}

pub fn build_synthetic_nds() -> Vec<u8> {
    let rom_size = 0x20000usize;
    let arm9_offset = 0x200usize;
    let arm9_addr = 0x0200_0000u32;
    let arm7_offset = 0x280usize;
    let arm7_addr = 0x0238_0000u32;
    let arm9_code: [u32; 25] = [
        0xE59F_0018, 0xE3A0_105A, 0xE580_1000,
        0xE59F_2010, 0xE280_3004, 0xE59F_400C,
        0xE882_0019,
        0xEA00_0002,
        0x0200_1000, 0x0400_00D4, 0x8400_0001,
        0xE3A0_5301, 0xE3A0_6801, 0xE585_6000,
        0xE59F_6020, 0xE585_6304,
        0xE595_6130, 0xE1E0_6006,
        0xE1A0_6B06, 0xE1A0_6B26, 0xE066_6286,
        0xE3A0_7405, 0xE1C7_60B0,
        0xEAFF_FFEE,
        0x0000_8003,
    ];
    let mut rom = vec![0u8; rom_size];
    rom[0x000..0x008].copy_from_slice(b"DUSTTEST");
    rom[0x00C..0x010].copy_from_slice(b"DUST");
    rom[0x010..0x012].copy_from_slice(b"00");
    rom[0x01E] = 3;
    rom[0x020..0x024].copy_from_slice(&(arm9_offset as u32).to_le_bytes());
    rom[0x024..0x028].copy_from_slice(&arm9_addr.to_le_bytes());
    rom[0x028..0x02C].copy_from_slice(&arm9_addr.to_le_bytes());
    rom[0x02C..0x030].copy_from_slice(&((arm9_code.len() * 4) as u32).to_le_bytes());
    rom[0x030..0x034].copy_from_slice(&(arm7_offset as u32).to_le_bytes());
    rom[0x034..0x038].copy_from_slice(&arm7_addr.to_le_bytes());
    rom[0x038..0x03C].copy_from_slice(&arm7_addr.to_le_bytes());
    rom[0x03C..0x040].copy_from_slice(&4u32.to_le_bytes());
    rom[0x080..0x084].copy_from_slice(&((arm7_offset + 4) as u32).to_le_bytes());
    rom[0x084..0x088].copy_from_slice(&0x4000u32.to_le_bytes());
    for (i, &w) in arm9_code.iter().enumerate() {
        let off = arm9_offset + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    rom[arm7_offset..arm7_offset + 4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    // MODBUS CRC-16 over 0x000..0x15E
    let mut crc = 0xFFFFu16;
    for &b in &rom[..0x15E] {
        crc ^= b as u16;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    rom
}

fn build_ds_emu<E: Engine>(
    rom_bytes: &[u8],
    engine: E,
    audio_backend: Box<dyn audio::Backend>,
    audio_sample_chunk_size: u16,
) -> Emu<E> {
    let model = Model::Ds;
    let firmware = Flash::new(
        SaveContents::Existing(firmware::default(model)),
        firmware::id_for_model(model),
    )
    .ok()
    .unwrap();
    let padded_len = rom_bytes.len().next_power_of_two().max(128 * 1024);
    let mut boxed = BoxedByteSlice::new_zeroed(padded_len);
    boxed[..rom_bytes.len()].copy_from_slice(rom_bytes);
    let rom: Box<dyn ds_slot::rom::Contents> = Box::new(boxed);
    let spi = ds_slot::spi::Empty::new().into();
    let (renderer_3d_tx, renderer_3d_rx) = soft3d::init();
    let renderer_2d = dust_soft_2d::sync::Renderer::new(Box::new(renderer_3d_rx));
    let mut builder = Builder::new(
        firmware,
        Some(rom),
        spi,
        audio_backend,
        None,
        Box::new(rtc::DummyBackend),
        Box::new(renderer_2d),
        Box::new(renderer_3d_tx),
        None,
    );
    builder.model = model;
    builder.direct_boot = true;
    builder.audio_sample_chunk_size = audio_sample_chunk_size;
    if let Ok(path) = std::env::var("DUST_ARM7_BIOS") {
        if let Ok(data) = std::fs::read(path) {
            if data.len() == dust_core::cpu::arm7::BIOS_SIZE {
                let mut buf = zeroed_box::<Bytes<{ dust_core::cpu::arm7::BIOS_SIZE }>>();
                buf.copy_from_slice(&data);
                builder.arm7_bios = Some(buf);
            }
        }
    }
    builder.build(engine).ok().unwrap()
}

fn build_e2e_emu<E: Engine>(rom_bytes: &[u8], engine: E) -> Emu<E> {
    build_ds_emu(
        rom_bytes,
        engine,
        Box::new(audio::DummyBackend),
        audio::DEFAULT_OUTPUT_SAMPLE_CHUNK_SIZE,
    )
}

fn ds_keys_for_frame(frame_idx: usize) -> dust_core::emu::input::Keys {
    use dust_core::emu::input::Keys;
    match frame_idx % 8 {
        0 => Keys::A,
        1 => Keys::B,
        2 => Keys::SELECT,
        3 => Keys::START,
        4 => Keys::RIGHT,
        5 => Keys::LEFT,
        6 => Keys::UP,
        _ => Keys::DOWN,
    }
}

fn ds_e2e_checksum<E: Engine>(emu: &Emu<E>) -> u64 {
    let mut h = fnv1a_init();
    let fb = emu.gpu.renderer_2d().framebuffer();
    for screen in 0..2 {
        for &px in &fb[screen] {
            h = fnv1a_u32(h, px);
        }
    }
    // Include DMA3 sentinel word at 0x0200_1004.
    let dma_word = emu.main_mem().read_le::<u32>(0x1004);
    h = fnv1a_u32(h, dma_word);
    h
}

fn run_ds_e2e_once<E: Engine>(
    rom_bytes: &[u8],
    frames: usize,
    name: &'static str,
    make_engine: impl Fn() -> E,
) -> BenchResult {
    use dust_core::emu::input::Keys;
    let mut emu = build_e2e_emu(rom_bytes, make_engine());
    let mut samples = Vec::with_capacity(frames);
    let mut total_ns = 0u64;
    let all_keys = Keys::A | Keys::B | Keys::SELECT | Keys::START | Keys::RIGHT | Keys::LEFT | Keys::UP | Keys::DOWN | Keys::R | Keys::L;
    for f in 0..frames {
        emu.release_keys(all_keys);
        emu.press_keys(ds_keys_for_frame(f));
        let t0 = Instant::now();
        let _ = emu.run();
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
    }
    let chk = ds_e2e_checksum(&emu);
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "ds",
        name,
        unit: "fps",
        ns: total_ns,
        ops: frames as u64,
        p50_ns,
        p99_ns,
        checksum: chk,
    }
}

pub fn run_ds_e2e_benches(frames: usize) -> Vec<(&'static str, BenchResult)> {
    let rom = build_synthetic_nds();
    let interp = run_ds_e2e_once(&rom, frames, "ds_e2e_headless_60f", || Interpreter);
    let jit = run_ds_e2e_once(&rom, frames, "ds_e2e_headless_60f_jit", || Jit);
    if interp.checksum != jit.checksum {
        eprintln!(
            "WARN: DS E2E Interp vs JIT mismatch: interp={} vs jit={}",
            interp.checksum, jit.checksum
        );
    }
    vec![("e2e", interp), ("ref", jit)]
}

// ---------------------------------------------------------------------------
// 5. Real ROM benchmark (`--rom <path.nds> --frames <N>`)
// ---------------------------------------------------------------------------
//
// `ROM_RESULT` hash scheme (shared with the Blood harness):
// - All hashes are FNV-1a 64-bit: offset basis 0xCBF29CE484222325, prime 0x100000001B3.
// - `fb_hash`: every framebuffer pixel as u32 little-endian, top screen (0) then bottom
//   screen (1), 2 * 256 * 192 pixels total.
// - `ram_hash`: raw bytes of the 4 MiB DS main RAM (0x0200_0000..0x0240_0000).
// - `audio_hash`: captured stereo output samples as i16 little-endian, interleaved L,R,
//   in emission order. dust-core outputs u16 samples in 0..=0x3FF; each is cast to i16
//   (`sample as i16`, so 0 silence stays 0). Capture runs with chunk size 1 to keep all
//   samples, including the tail that the default 0x200 chunk would retain.
// - `state_hash`: FNV-1a over the u64 frame count (frames executed) as 8 bytes LE.
// - `audio_samples`: total number of i16 samples hashed (2 per stereo frame).

struct CaptureAudioBackend {
    samples: Rc<RefCell<Vec<i16>>>,
}

impl audio::Backend for CaptureAudioBackend {
    fn handle_sample_chunk(&mut self, samples: &mut Vec<[audio::OutputSample; 2]>) {
        let mut out = self.samples.borrow_mut();
        for &[l, r] in samples.iter() {
            out.push(l as i16);
            out.push(r as i16);
        }
        samples.clear();
    }
}

pub struct DsRomResult {
    pub bench: BenchResult,
    pub frames: usize,
    pub total_ns: u64,
    pub fb_hash: u64,
    pub ram_hash: u64,
    pub audio_hash: u64,
    pub audio_samples: usize,
    pub state_hash: u64,
}

impl DsRomResult {
    pub fn print_rom_result(&self) {
        let total_ms = self.total_ns as f64 / 1_000_000.0;
        let ms_per_frame = total_ms / self.frames as f64;
        let fps = if self.total_ns == 0 {
            0.0
        } else {
            self.frames as f64 * 1_000_000_000.0 / self.total_ns as f64
        };
        println!(
            "ROM_RESULT console=ds name=ds_rom frames={} ms={:.3} ms_per_frame={:.3} fps={:.2} fb_hash=0x{:016x} ram_hash=0x{:016x} audio_hash=0x{:016x} audio_samples={} state_hash=0x{:016x}",
            self.frames,
            total_ms,
            ms_per_frame,
            fps,
            self.fb_hash,
            self.ram_hash,
            self.audio_hash,
            self.audio_samples,
            self.state_hash
        );
    }
}

fn ds_rom_hashes<E: Engine>(emu: &Emu<E>, audio: &[i16], frames: usize) -> (u64, u64, u64, u64) {
    let mut fb_hash = fnv1a_init();
    let fb = emu.gpu.renderer_2d().framebuffer();
    for screen in 0..2 {
        for &px in &fb[screen] {
            fb_hash = fnv1a_u32(fb_hash, px);
        }
    }
    // Non-debugger DS main RAM window is 4 MiB (mask 0x3F_FFFF).
    let ram = unsafe { std::slice::from_raw_parts(emu.main_mem().as_ptr(), 0x40_0000) };
    let ram_hash = fnv1a_bytes(fnv1a_init(), ram);
    let mut audio_hash = fnv1a_init();
    for &sample in audio {
        audio_hash = fnv1a_bytes(audio_hash, &sample.to_le_bytes());
    }
    let state_hash = fnv1a_u64(fnv1a_init(), frames as u64);
    (fb_hash, ram_hash, audio_hash, state_hash)
}

pub fn run_ds_rom_bench(
    path: &std::path::Path,
    frames: usize,
) -> Result<DsRomResult, String> {
    use dust_core::emu::input::Keys;
    let rom = std::fs::read(path).map_err(|e| format!("failed to read DS ROM: {e}"))?;
    let audio_samples = Rc::new(RefCell::new(Vec::<i16>::new()));
    let backend = Box::new(CaptureAudioBackend {
        samples: Rc::clone(&audio_samples),
    });
    let mut emu = build_ds_emu(&rom, Interpreter, backend, 1);
    let mut samples = Vec::with_capacity(frames);
    let all_keys = Keys::A
        | Keys::B
        | Keys::SELECT
        | Keys::START
        | Keys::RIGHT
        | Keys::LEFT
        | Keys::UP
        | Keys::DOWN
        | Keys::R
        | Keys::L;
    let t_total_0 = Instant::now();
    for f in 0..frames {
        emu.release_keys(all_keys);
        emu.press_keys(ds_keys_for_frame(f));
        let t0 = Instant::now();
        let _ = emu.run();
        let dt = t0.elapsed().as_nanos() as u64;
        samples.push(dt);
    }
    let total_ns = t_total_0.elapsed().as_nanos() as u64;
    let chk = ds_e2e_checksum(&emu);
    let audio = audio_samples.borrow();
    let audio_count = audio.len();
    let (fb_hash, ram_hash, audio_hash, state_hash) = ds_rom_hashes(&emu, &audio, frames);
    if std::env::var("DUST_DEBUG_STATE").is_ok() {
        let r9 = emu.arm9.regs();
        let r7 = emu.arm7.regs();
        println!("RUST_STATE pc9={:08x} pc7={:08x} sp9={:08x} sp7={:08x} cpsr9={:08x} cpsr7={:08x}", r9.gprs[15], r7.gprs[15], r9.gprs[13], r7.gprs[13], 0u32, 0u32);
    }
    if let Ok(path) = std::env::var("DUST_DUMP_RAM") {
        let ram = unsafe { std::slice::from_raw_parts(emu.main_mem().as_ptr(), 0x40_0000) };
        let _ = std::fs::write(path, ram);
    }
    drop(audio);
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    Ok(DsRomResult {
        bench: BenchResult {
            console: "ds",
            name: "ds_rom",
            unit: "fps",
            ns: total_ns,
            ops: frames as u64,
            p50_ns,
            p99_ns,
            checksum: chk,
        },
        frames,
        total_ns,
        fb_hash,
        ram_hash,
        audio_hash,
        audio_samples: audio_count,
        state_hash,
    })
}
