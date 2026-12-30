use crate::{
    render::{bgs, effects, objs},
    BgObjPixel, Buffers, ObjPixel, RenderingData, Vram, WindowPixel,
};
use core::cell::UnsafeCell;
use dust_core::{
    gpu::{
        engine_2d::{
            AffineBgIndex, BgControl, BgIndex, BrightnessControl, ColorEffectsControl, Control,
            EngineA, Role,
        },
        Scanline, SCREEN_WIDTH,
    },
    utils::{mem_prelude::*, Bytes},
};

struct TestBuffers {
    obj_window: UnsafeCell<[u8; SCREEN_WIDTH / 8]>,
    obj_scanline: UnsafeCell<Scanline<ObjPixel>>,
    window: UnsafeCell<Scanline<WindowPixel, { SCREEN_WIDTH + 7 }>>,
    bg_obj_scanline: UnsafeCell<Scanline<BgObjPixel>>,
}

impl TestBuffers {
    fn new() -> Self {
        Self {
            obj_window: UnsafeCell::new([0; SCREEN_WIDTH / 8]),
            obj_scanline: UnsafeCell::new(Scanline([ObjPixel(0); SCREEN_WIDTH])),
            window: UnsafeCell::new(Scanline([WindowPixel(0x3F); SCREEN_WIDTH + 7])),
            bg_obj_scanline: UnsafeCell::new(Scanline([BgObjPixel(0); SCREEN_WIDTH])),
        }
    }
}

impl Buffers for TestBuffers {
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

struct TestRenderingData {
    control: Control,
    master_brightness_control: BrightnessControl,
    master_brightness_factor: u32,
    bg_control: [BgControl; 4],
    bg_priority: [u8; 4],
    bg_scroll: [[u16; 2]; 4],
    affine_x_incr: [[i16; 2]; 2],
    affine_pos: [[i32; 2]; 2],
    color_effects_control: ColorEffectsControl,
    blend_coeffs: (u8, u8),
    brightness_coeff: u8,
    engine_3d_enabled_in_frame: bool,
}

impl Default for TestRenderingData {
    fn default() -> Self {
        Self {
            control: Control(0),
            master_brightness_control: BrightnessControl(0),
            master_brightness_factor: 0,
            bg_control: [BgControl(0); 4],
            bg_priority: [0; 4],
            bg_scroll: [[0; 2]; 4],
            affine_x_incr: [[0; 2]; 2],
            affine_pos: [[0; 2]; 2],
            color_effects_control: ColorEffectsControl(0),
            blend_coeffs: (0, 0),
            brightness_coeff: 0,
            engine_3d_enabled_in_frame: false,
        }
    }
}

impl RenderingData for TestRenderingData {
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

    fn affine_bg_x_incr(&self, i: AffineBgIndex) -> [i16; 2] {
        self.affine_x_incr[i.get() as usize]
    }

    fn affine_bg_pos(&self, i: AffineBgIndex) -> [i32; 2] {
        self.affine_pos[i.get() as usize]
    }

    fn increase_affine_bg_pos(&mut self, _i: AffineBgIndex) {}

    fn color_effects_control(&self) -> ColorEffectsControl {
        self.color_effects_control
    }

    fn blend_coeffs(&self) -> (u8, u8) {
        self.blend_coeffs
    }

    fn brightness_coeff(&self) -> u8 {
        self.brightness_coeff
    }

    fn engine_3d_enabled_in_frame(&self) -> bool {
        self.engine_3d_enabled_in_frame
    }
}

struct TestVram<R: Role, const BG_VRAM_LEN: usize, const OBJ_VRAM_LEN: usize> {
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
    TestVram<R, BG_VRAM_LEN, OBJ_VRAM_LEN>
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
    Vram<R, BG_VRAM_LEN, OBJ_VRAM_LEN> for TestVram<R, BG_VRAM_LEN, OBJ_VRAM_LEN>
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

fn setup_color_effects_buffers() -> (TestBuffers, TestRenderingData) {
    let buffers = TestBuffers::new();
    let data = TestRenderingData {
        color_effects_control: ColorEffectsControl(0)
            .with_target_1_mask(1 << 0) // BG0
            .with_target_2_mask(1 << 1), // BG1
        blend_coeffs: (8, 8),
        brightness_coeff: 8,
        ..Default::default()
    };

    let top_rgb = 0x3_F000; // B=63
    let bot_rgb = 0x0_003F; // R=63

    unsafe {
        let scanline = buffers.bg_obj_scanline();
        let window = buffers.window();

        // Pixel 0: semi-transparent OBJ (force_blending) over BG1 with window color_effects_enabled = false
        window.0[0] = WindowPixel(0x1F);
        scanline.0[0] = BgObjPixel(0)
            .with_rgb(top_rgb)
            .with_color_effects_mask(1 << 4)
            .with_force_blending(true)
            .with_bot_rgb(bot_rgb)
            .with_bot_color_effects_mask(1 << 1);

        // Pixel 1: custom-alpha bitmap OBJ with alpha = 16 (opaque) and window color_effects_enabled = false
        window.0[1] = WindowPixel(0x1F);
        scanline.0[1] = BgObjPixel(0)
            .with_rgb(top_rgb)
            .with_color_effects_mask(1 << 4)
            .with_force_blending(true)
            .with_custom_alpha(true)
            .with_alpha(16)
            .with_bot_rgb(bot_rgb)
            .with_bot_color_effects_mask(1 << 1);

        // Pixel 2: 3D pixel over BG1 with window color_effects_enabled = false
        window.0[2] = WindowPixel(0x1F);
        scanline.0[2] = BgObjPixel(0)
            .with_rgb(top_rgb)
            .with_color_effects_mask(1 << 0)
            .with_is_3d(true)
            .with_alpha(15)
            .with_bot_rgb(bot_rgb)
            .with_bot_color_effects_mask(1 << 1);

        // Pixel 3: normal BG0 over BG1 with window color_effects_enabled = false (should NOT blend/brighten)
        window.0[3] = WindowPixel(0x1F);
        scanline.0[3] = BgObjPixel(0)
            .with_rgb(top_rgb)
            .with_color_effects_mask(1 << 0)
            .with_bot_rgb(bot_rgb)
            .with_bot_color_effects_mask(1 << 1);

        // Pixel 4: normal BG0 over BG1 with window color_effects_enabled = true (SHOULD blend/brighten)
        window.0[4] = WindowPixel(0x3F);
        scanline.0[4] = BgObjPixel(0)
            .with_rgb(top_rgb)
            .with_color_effects_mask(1 << 0)
            .with_bot_rgb(bot_rgb)
            .with_bot_color_effects_mask(1 << 1);
    }

    (buffers, data)
}

#[test]
fn color_effects_window_priority_and_avx2_parity() {
    macro_rules! check_effect {
        ($effect: expr) => {{
            let (buf_all, data) = setup_color_effects_buffers();
            effects::all::apply_color_effects::<_, _, $effect>(&buf_all, &data);

            let scanline_all = unsafe { &buf_all.bg_obj_scanline().0 };
            // Pixel 0: force_blending ignores window.color_effects_enabled()
            assert_eq!(scanline_all[0].rgb(), 0x1_F01F);
            // Pixel 1: custom_alpha = 16 gives full top_rgb
            assert_eq!(scanline_all[1].rgb(), 0x3_F000);
            // Pixel 2: is_3d ignores window.color_effects_enabled() (alpha=15 -> 16/32)
            assert_eq!(scanline_all[2].rgb(), 0x1_F01F);
            // Pixel 3: normal BLDCNT is suppressed when window.color_effects_enabled() == false
            assert_eq!(scanline_all[3].rgb(), 0x3_F000);
            // Pixel 4: normal BLDCNT applies when window.color_effects_enabled() == true
            match $effect {
                0 => assert_eq!(scanline_all[4].rgb(), 0x3_F000),
                1 => assert_eq!(scanline_all[4].rgb(), 0x1_F01F),
                2 => assert_eq!(scanline_all[4].rgb(), 0x3_F7DF),
                _ => assert_eq!(scanline_all[4].rgb(), 0x2_0000),
            }

            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                let (buf_avx, data) = setup_color_effects_buffers();
                unsafe {
                    effects::avx2::apply_color_effects::<_, _, $effect>(&buf_avx, &data);
                }
                let scanline_avx = unsafe { &buf_avx.bg_obj_scanline().0 };
                for i in 0..8 {
                    assert_eq!(
                        scanline_avx[i].rgb(),
                        scanline_all[i].rgb(),
                        "AVX2 mismatch at pixel {i} for effect {}",
                        $effect
                    );
                }
            }
        }};
    }

    check_effect!(0);
    check_effect!(1);
    check_effect!(2);
    check_effect!(3);
}

#[test]
fn objs_ignore_dispcnt_a_tile_base() {
    let buffers = TestBuffers::new();
    let data = TestRenderingData {
        control: Control(0)
            .with_objs_enabled(true)
            .with_a_tile_base_raw(3) // 0x30000 - BG only, must NOT affect OBJs
            .with_obj_tile_1d_mapping(true),
        ..Default::default()
    };

    let mut vram = TestVram::<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>::new();
    // Put pixel data at OBJ VRAM offset 0 (tile 0), and different data at 0x30000
    vram.obj.write_le(0, 0x1111_1111u32);
    vram.obj.write_le(0x3_0000, 0x2222_2222u32);

    // OAM entry 0: normal 8x8 16-color OBJ at (0, 0), tile 0
    vram.oam.write_le(0, 0x0000u16);
    vram.oam.write_le(2, 0x0000u16);
    vram.oam.write_le(4, 0x0000u16);

    // OAM entry 1: rot/scale 8x8 16-color OBJ at (16, 0), tile 0, identity matrix
    vram.oam.write_le(8, 0x0100u16);
    vram.oam.write_le(10, 0x0010u16);
    vram.oam.write_le(12, 0x0000u16);
    vram.oam.write_le(0x06, 0x0100u16);
    vram.oam.write_le(0x1E, 0x0100u16);

    objs::prerender_objs::<EngineA, _, _, _, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>(
        &buffers, 0, &data, &vram,
    );

    let scanline = unsafe { &buffers.obj_scanline().0 };
    assert_eq!(scanline[0].pal_color(), 1);
    assert_eq!(scanline[16].pal_color(), 1);
}

#[test]
fn objs_2d_256_color_masks_tile_lsb() {
    let buffers = TestBuffers::new();
    let data = TestRenderingData {
        control: Control(0)
            .with_objs_enabled(true)
            .with_obj_tile_1d_mapping(false),
        ..Default::default()
    };

    let mut vram = TestVram::<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>::new();
    vram.obj.write_le(0, 0x03u8); // tile 0
    vram.obj.write_le(32, 0x07u8); // offset 32 (tile 1)

    // 256-color normal OBJ with odd tile_number = 1 -> should mask bit 0 and read tile 0
    vram.oam.write_le(0, 0x2000u16); // use_256_colors = true
    vram.oam.write_le(2, 0x0000u16);
    vram.oam.write_le(4, 0x0001u16); // tile_number = 1

    objs::prerender_objs::<EngineA, _, _, _, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>(
        &buffers, 0, &data, &vram,
    );

    let scanline = unsafe { &buffers.obj_scanline().0 };
    assert_eq!(scanline[0].pal_color(), 3);
}

#[test]
fn direct_color_bitmap_objs_stride_and_x_offset() {
    let buffers = TestBuffers::new();
    let data = TestRenderingData {
        control: Control(0)
            .with_objs_enabled(true)
            .with_obj_bitmap_1d_mapping(true),
        ..Default::default()
    };

    let mut vram = TestVram::<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>::new();
    // 16x16 bitmap OBJ (width_shift = 1, stride = 16 pixels = 32 bytes per row)
    // Line 1 starts at byte offset 32. Pixel (x=4, y=1) is at byte offset 32 + 8 = 40.
    // Pixel (x=1, y=1) is at byte offset 32 + 2 = 34.
    vram.obj.write_le(34, 0x801Fu16); // red
    vram.obj.write_le(40, 0x83E0u16); // green

    // OAM entry 0: normal 16x16 direct-color bitmap OBJ (mode=3, shape=0, size=1, alpha=15)
    // Placed at x = -4 so x_in_obj starts at 4.
    vram.oam.write_le(0, 0x0C00u16);
    vram.oam.write_le(2, 0x4000u16 | ((-4i16 as u16) & 0x1FF));
    vram.oam.write_le(4, 0xF000u16);

    // OAM entry 1: rot/scale 16x16 direct-color bitmap OBJ at x = 32, y = 0, identity matrix
    vram.oam.write_le(8, 0x0D00u16);
    vram.oam.write_le(10, 0x4020u16);
    vram.oam.write_le(12, 0xF000u16);
    vram.oam.write_le(0x06, 0x0100u16);
    vram.oam.write_le(0x1E, 0x0100u16);

    objs::prerender_objs::<EngineA, _, _, _, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>(
        &buffers, 1, &data, &vram,
    );

    let scanline = unsafe { &buffers.obj_scanline().0 };
    // Normal OBJ with x_start = -4 -> screen x = 0 reads obj x = 4 -> green (0x83E0)
    assert_eq!(scanline[0].raw_color(), 0x83E0);
    // Rot/scale OBJ at x = 32 -> screen x = 33 reads obj x = 1 -> red (0x801F), screen x = 36 reads obj x = 4 -> green (0x83E0)
    assert_eq!(scanline[33].raw_color(), 0x801F);
    assert_eq!(scanline[36].raw_color(), 0x83E0);
}

#[test]
fn bg_affine_avx2_matches_scalar() {
    #[cfg(target_arch = "x86_64")]
    if !is_x86_feature_detected!("avx2") {
        return;
    }

    let mut data = TestRenderingData::default();
    data.bg_control[2] = BgControl(0).with_size_key(0); // 128x128 (16x16 tiles)
    data.affine_x_incr[0] = [0x0100, 0x0040]; // dx = 1.0, dy = 0.25
    data.affine_pos[0] = [0x0200, 0x0100]; // start (2.0, 1.0)

    let mut vram = TestVram::<EngineA, { EngineA::BG_VRAM_LEN }, { EngineA::OBJ_VRAM_LEN }>::new();
    for i in 0..256 {
        vram.bg.write(i, (i & 3) as u8);
    }
    for t in 0..4 {
        for p in 0..64 {
            vram.bg.write(t * 64 + p, ((t * 16 + p) as u8).max(1));
        }
    }
    for c in 1..256 {
        vram.bg_palette.write_le(c * 2, (c as u16) | 0x8000);
    }

    let buf_all = TestBuffers::new();
    bgs::all::render_scanline_bg_affine::<
        EngineA,
        _,
        _,
        _,
        { EngineA::BG_VRAM_LEN },
        { EngineA::OBJ_VRAM_LEN },
        false,
    >(&buf_all, AffineBgIndex::new(0), &data, &vram);

    #[cfg(target_arch = "x86_64")]
    {
        let buf_avx = TestBuffers::new();
        unsafe {
            bgs::avx2::render_scanline_bg_affine::<
                EngineA,
                _,
                _,
                _,
                { EngineA::BG_VRAM_LEN },
                { EngineA::OBJ_VRAM_LEN },
                false,
            >(&buf_avx, AffineBgIndex::new(0), &data, &vram);
        }

        let scanline_all = unsafe { &buf_all.bg_obj_scanline().0 };
        let scanline_avx = unsafe { &buf_avx.bg_obj_scanline().0 };
        for i in 0..SCREEN_WIDTH {
            assert_eq!(scanline_avx[i].0, scanline_all[i].0, "Mismatch at pixel {i}");
        }
    }
}
