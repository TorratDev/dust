#![cfg(feature = "jit")]

use dust_core::{
    audio,
    cpu::{interpreter::Interpreter, jit::Jit, Engine},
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

    // Header fields for direct boot:
    // 0x020: arm9 rom offset (0x4000)
    // 0x024: arm9 entry addr (0x0200_0000)
    // 0x028: arm9 ram addr   (0x0200_0000)
    // 0x02C: arm9 size
    let arm9_off = 0x8000u32;
    let arm9_addr = 0x0200_0000u32;
    let arm9_size = (arm9_code.len() * 4).max(4) as u32;

    // 0x030: arm7 rom offset (0x10000)
    // 0x034: arm7 entry addr (0x0230_0000)
    // 0x038: arm7 ram addr   (0x0230_0000)
    // 0x03C: arm7 size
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

    // Default infinite branch if empty
    if arm9_code.is_empty() {
        rom[0x8000..0x8004].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    } else {
        for (i, &w) in arm9_code.iter().enumerate() {
            let off = 0x8000 + i * 4;
            rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
        }
    }

    if arm7_code.is_empty() {
        rom[0x10000..0x10004].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    } else {
        for (i, &w) in arm7_code.iter().enumerate() {
            let off = 0x10000 + i * 4;
            rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
        }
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

fn run_both(arm9_code: &[u32], arm7_code: &[u32], _arm9_cycles: u64, _arm7_cycles: u64) -> (Emu<Interpreter>, Emu<Jit>) {
    let mut interp = build_emu(Interpreter, arm9_code, arm7_code);
    let mut jit = build_emu(Jit, arm9_code, arm7_code);

    interp.run();
    jit.run();
    (interp, jit)
}

fn assert_arm9_regs_eq(interp: &Emu<Interpreter>, jit: &Emu<Jit>, check_regs: &[usize]) {
    let ri = interp.arm9.regs();
    let rj = jit.arm9.regs();
    for &r in check_regs {
        assert_eq!(
            ri.gprs[r], rj.gprs[r],
            "ARM9 r{r} mismatch: interp={:#010X}, jit={:#010X}",
            ri.gprs[r], rj.gprs[r]
        );
    }
    let ci = interp.arm9.cpsr().raw() & 0xF800_00FF;
    let cj = jit.arm9.cpsr().raw() & 0xF800_00FF;
    assert_eq!(
        ci, cj,
        "ARM9 CPSR mismatch: interp={ci:#010X}, jit={cj:#010X}"
    );
}

fn assert_arm7_regs_eq(interp: &Emu<Interpreter>, jit: &Emu<Jit>, check_regs: &[usize]) {
    let ri = interp.arm7.regs();
    let rj = jit.arm7.regs();
    for &r in check_regs {
        assert_eq!(
            ri.gprs[r], rj.gprs[r],
            "ARM7 r{r} mismatch: interp={:#010X}, jit={:#010X}",
            ri.gprs[r], rj.gprs[r]
        );
    }
    let ci = interp.arm7.cpsr().raw() & 0xF000_00FF;
    let cj = jit.arm7.cpsr().raw() & 0xF000_00FF;
    assert_eq!(
        ci, cj,
        "ARM7 CPSR mismatch: interp={ci:#010X}, jit={cj:#010X}"
    );
}

#[test]
fn arm9_alu_shifts_and_flags() {
    let code = [
        0xE3A0_0001, // mov r0, #1
        0xE3A0_1005, // mov r1, #5
        0xE080_2101, // add r2, r0, r1, lsl #2   -> 21
        0xE3A0_30FF, // mov r3, #0xFF
        0xE1B0_4003, // movs r4, r3, lsl #0      -> 0xFF, C unchanged
        0xE3E0_5000, // mvn r5, #0               -> 0xFFFF_FFFF
        0xE1B0_6025, // movs r6, r5, lsr #32     -> 0, Z=1, C=1
        0xE1B0_7065, // movs r7, r5, ror #0 (RRX)-> 0xFFFF_FFFF (with C=1)
        0xE3A0_8020, // mov r8, #32
        0xE1B0_9815, // movs r9, r5, lsl r8      -> 0, Z=1, C=1
        0xE3A0_A021, // mov r10, #33
        0xE1B0_BA55, // movs r11, r5, asr r10    -> 0xFFFF_FFFF, N=1, C=1
        0xE16F_C013, // clz r12, r3              -> 24
        0xEAFF_FFFE, // b .
    ];
    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &(0..=12).collect::<Vec<_>>());
}

#[test]
fn arm9_conditions_and_multiplies() {
    let code = [
        0xE3A0_000A, // mov r0, #10
        0xE350_000A, // cmp r0, #10 (Z=1, C=1)
        0x03A0_1001, // moveq r1, #1
        0x13A0_1002, // movne r1, #2
        0x83A0_2003, // movhi r2, #3 (C=1 && Z=0 -> false)
        0x93A0_2004, // movls r2, #4 (true)
        0xA3A0_3005, // movge r3, #5 (true)
        0xC3A0_4006, // movgt r4, #6 (false)
        0xD3A0_4007, // movle r4, #7 (true)
        0xE3A0_5007, // mov r5, #7
        0xE006_0591, // mul r6, r1, r5           -> 7
        0xE027_5691, // mla r7, r1, r6, r5       -> 14
        0xE3A0_8000, // mov r8, #0
        0xE3E0_9003, // mvn r9, #3               -> -4
        0xE0C8_B995, // smull r11, r8, r5, r9    -> 7 * -4 = -28
        0xEAFF_FFFE, // b .
    ];
    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &(0..=11).collect::<Vec<_>>());
}

#[test]
fn arm9_memory_ldm_stm_and_unaligned() {
    let code = [
        0xE3A0_0308, // mov r0, #0x2000_0000 (Wait: 0x08 << 24 = 0x0800_0000; let's use 0x0200_1000)
        0xE3A0_0402, // mov r0, #0x0200_0000
        0xE280_0C10, // add r0, r0, #0x1000      -> 0x0200_1000
        0xE3A0_1012, // mov r1, #0x12
        0xE381_1C34, // orr r1, r1, #0x3400
        0xE580_1000, // str r1, [r0]
        0xE590_2001, // ldr r2, [r0, #1]         -> unaligned rotation!
        0xE1D0_30F0, // ldrsh r3, [r0]
        0xE1C0_10B4, // strh r1, [r0, #4]
        0xE1D0_40B4, // ldrh r4, [r0, #4]
        0xE3A0_50AA, // mov r5, #0xAA
        0xE540_5002, // strb r5, [r0, #-2]       -> writeback? no, pre no-wb
        0xE550_6002, // ldrb r6, [r0, #-2]
        0xE3A0_7011, // mov r7, #0x11
        0xE3A0_8022, // mov r8, #0x22
        0xE8A0_0180, // stmia r0!, {r7, r8}
        0xE830_0600, // ldmdb r0!, {r9, r10}
        0xEAFF_FFFE, // b .
    ];
    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &(0..=10).collect::<Vec<_>>());
}

#[test]
fn arm9_thumb_interworking_and_push_pop() {
    // Thumb code placed at 0x0200_0020 (2 instructions per u32):
    // 0x0200_0020: mov r0, #10 (0x200A) | mov r1, #20 (0x2114)
    // 0x0200_0024: add r0, r0, r1 (0x1840) | push {r0, r1, lr} (0xB503)
    // 0x0200_0028: mov r0, #0 (0x2000) | pop {r2, r3} (0xBC0C)
    // 0x0200_002C: pop {pc} (0xBD00)
    let code = [
        0xE28F_E004, // add lr, pc, #4           -> 0x0200_000C (mov r4, #0x77)
        0xE28F_0019, // add r0, pc, #25          -> 0x0200_0021 (Thumb target)
        0xE12F_FF10, // bx r0
        0xE3A0_4077, // mov r4, #0x77 (landed back from Thumb pop {pc})
        0xEAFF_FFFE, // b .
        0xE1A0_0000, // nop
        0xE1A0_0000, // nop
        0xE1A0_0000, // nop
        0x2114_200A, // Thumb: mov r0, #10; mov r1, #20
        0xB503_1840, // Thumb: add r0, r0, r1; push {r0, r1, lr}
        0xBC0C_2000, // Thumb: mov r0, #0; pop {r2, r3}
        0x46C0_BD00, // Thumb: pop {pc}; nop
    ];
    let (mut interp, mut jit) = run_both(&code, &[], 500, 500);
    // Initialize SP so push/pop has valid RAM
    let _ = (&mut interp, &mut jit);
    assert_arm9_regs_eq(&interp, &jit, &[0, 1, 2, 3, 4, 13, 14]);
}

#[test]
fn arm9_self_modifying_code() {
    // At 0x18: mov r0, #2 (1st time -> 2), 0x1C: str r1, [r2] (overwrites 0x18!), 0x20: cmp r0, #42; 0x24: bne 0x18; 0x28: b .
    let smc_code = [
        0xE3A0_0000, // 0x00: mov r0, #0
        0xE59F_1020, // 0x04: ldr r1, [pc, #32]  -> [0x04+8+32 = 0x2C]
        0xE28F_2008, // 0x08: add r2, pc, #8     -> 0x08+8+8 = 0x18
        0xE1A0_0000, // 0x0C: nop
        0xE1A0_0000, // 0x10: nop
        0xE1A0_0000, // 0x14: nop
        0xE3A0_0002, // 0x18: mov r0, #2 (overwritten to mov r0, #42)
        0xE582_1000, // 0x1C: str r1, [r2]
        0xE350_002A, // 0x20: cmp r0, #42
        0x1AFF_FFFB, // 0x24: bne 0x18
        0xEAFF_FFFE, // 0x28: b .
        0xE3A0_002A, // 0x2C: .word 0xE3A0_002A (mov r0, #42)
    ];
    let (interp, jit) = run_both(&smc_code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &[0, 1, 2]);
    assert_eq!(jit.arm9.regs().gprs[0], 42);
}

#[test]
fn arm9_smc_in_second_4k_subpage() {
    // The SMC target at 0x0200_1020 is compiled and executed once before being overwritten.
    // It sits in the second 4 KiB subpage of the 16 KiB page containing the entry trampoline,
    // so disabling only the 16 KiB page base's 4 KiB subpage leaves a stale cached block.
    let mut code = vec![0u32; 0x1030 / 4];
    code[0] = 0xEA00_03FE; // b 0x0200_1000
    let subpage = [
        0xE3A0_0000, // 0x1000: mov r0, #0
        0xEB00_0005, // 0x1004: bl 0x1020
        0xE59F_1018, // 0x1008: ldr r1, [pc, #24] -> [0x1028]
        0xE59F_2018, // 0x100C: ldr r2, [pc, #24] -> [0x102C]
        0xE582_1000, // 0x1010: str r1, [r2]
        0xEB00_0001, // 0x1014: bl 0x1020
        0xEAFF_FFFE, // 0x1018: b .
        0xE1A0_0000, // 0x101C: nop
        0xE280_0001, // 0x1020: add r0, r0, #1 (first call: r0 = 1)
        0xE12F_FF1E, // 0x1024: bx lr
        0xE3A0_002A, // 0x1028: mov r0, #42 (replacement instruction)
        0x0200_1020, // 0x102C: target address
    ];
    code[0x1000 / 4..0x1000 / 4 + subpage.len()].copy_from_slice(&subpage);

    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &[0, 1, 2]);
    assert_eq!(interp.arm9.regs().gprs[0], 42);
    assert_eq!(jit.arm9.regs().gprs[0], 42);
}

fn run_mirror_smc(mirror_base: u32) {
    let code = [
        0xE3A0_0000,          // 0x00: mov r0, #0
        0xEB00_0005,          // 0x04: bl 0x20
        0xE59F_1018,          // 0x08: ldr r1, [pc, #24] -> [0x28]
        0xE59F_2018,          // 0x0C: ldr r2, [pc, #24] -> [0x2C]
        0xE582_1000,          // 0x10: str r1, [r2] (through mirror)
        0xEB00_0001,          // 0x14: bl 0x20
        0xEAFF_FFFE,          // 0x18: b .
        0xE1A0_0000,          // 0x1C: nop
        0xE280_0001,          // 0x20: add r0, r0, #1 (first call: r0 = 1)
        0xE12F_FF1E,          // 0x24: bx lr
        0xE3A0_002A,          // 0x28: mov r0, #42 (replacement instruction)
        mirror_base + 0x20,   // 0x2C: mirrored target address
    ];
    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &[0, 1, 2]);
    assert_eq!(interp.arm9.regs().gprs[0], 42);
    assert_eq!(
        jit.arm9.regs().gprs[0],
        42,
        "mirror {mirror_base:#010X} did not invalidate the compiled block"
    );
}

#[test]
fn arm9_mirror_smc_0240_0000() {
    run_mirror_smc(0x0240_0000);
}

#[test]
fn arm9_mirror_smc_0280_0000() {
    run_mirror_smc(0x0280_0000);
}

#[test]
fn arm9_fetch_across_4k_page_boundary() {
    let mut code = vec![0u32; 0x1008 / 4];
    code[0] = 0xEA00_03FC; // b 0x0200_0FF8
    let boundary = [
        0xE3A0_0010, // 0x0FF8: mov r0, #0x10
        0xE280_0020, // 0x0FFC: add r0, r0, #0x20
        0xE280_0003, // 0x1000: add r0, r0, #3
        0xEAFF_FFFE, // 0x1004: b .
    ];
    code[0x0FF8 / 4..].copy_from_slice(&boundary);

    let (interp, jit) = run_both(&code, &[], 500, 500);
    assert_arm9_regs_eq(&interp, &jit, &[0]);
    assert_eq!(interp.arm9.regs().gprs[0], 0x33);
    assert_eq!(jit.arm9.regs().gprs[0], 0x33);
}

#[test]
fn arm9_and_arm7_loops_with_idle_b_loop_parity() {
    let arm9_code = [
        0xE3A0_0010, // mov r0, #16
        0xE3A0_1000, // mov r1, #0
        0xE081_1000, // add r1, r1, r0
        0xE250_0001, // subs r0, r0, #1
        0x1AFF_FFFC, // bne 0x08
        0xEAFF_FFFE, // b .
    ];
    let arm7_code = [
        0xE3A0_0C01, // mov r0, #0x100
        0xE3A0_1000, // mov r1, #0
        0xE3A0_2000, // mov r2, #0
        0xE081_1000, // add r1, r1, r0
        0xE282_2001, // add r2, r2, #1
        0xE250_0001, // subs r0, r0, #1
        0x1AFF_FFFB, // bne 0x0C
        0xEAFF_FFFE, // b .
    ];

    let mut interp = build_emu(Interpreter, &arm9_code, &arm7_code);
    let mut jit = build_emu(Jit, &arm9_code, &arm7_code);

    let mut prev_arm9: Option<[u32; 16]> = None;
    let mut prev_arm7: Option<[u32; 16]> = None;
    for frame in 0..2 {
        interp.run();
        jit.run();
        assert_arm9_regs_eq(&interp, &jit, &(0..=14).collect::<Vec<_>>());
        assert_arm7_regs_eq(&interp, &jit, &(0..=14).collect::<Vec<_>>());

        let arm9_regs = jit.arm9.regs().gprs;
        let arm7_regs = jit.arm7.regs().gprs;
        if let (Some(prev9), Some(prev7)) = (prev_arm9, prev_arm7) {
            assert_eq!(
                &arm9_regs[..=14],
                &prev9[..=14],
                "ARM9 idle loop changed state after frame {frame}"
            );
            assert_eq!(
                &arm7_regs[..=14],
                &prev7[..=14],
                "ARM7 idle loop changed state after frame {frame}"
            );
        }
        prev_arm9 = Some(arm9_regs);
        prev_arm7 = Some(arm7_regs);
    }

    assert_eq!(jit.arm9.regs().gprs[0], 0);
    assert_eq!(jit.arm9.regs().gprs[1], 136);
    assert_eq!(jit.arm7.regs().gprs[0], 0);
    assert_eq!(jit.arm7.regs().gprs[1], 32896);
    assert_eq!(jit.arm7.regs().gprs[2], 256);
}

#[test]
fn arm7_basic_alu_and_mem() {
    let code = [
        0xE3A0_0015, // mov r0, #0x15
        0xE3A0_102A, // mov r1, #0x2A
        0xE080_2001, // add r2, r0, r1           -> 0x3F
        0xE041_3000, // sub r3, r1, r0           -> 0x15
        0xE3A0_4402, // mov r4, #0x0200_0000
        0xE284_4B0E, // add r4, r4, #0x3800      -> 0x0200_3800
        0xE584_2000, // str r2, [r4]
        0xE594_5000, // ldr r5, [r4]
        0xEAFF_FFFE, // b .
    ];
    let (interp, jit) = run_both(&[], &code, 500, 500);
    assert_arm7_regs_eq(&interp, &jit, &(0..=5).collect::<Vec<_>>());
}

#[test]
fn arm9_and_arm7_poll_idle_loop_parity() {
    // ARM9 spins polling a zero RAM word until an event/slice boundary; ARM7 spins in `b .`.
    let code = [
        0xE3A0_1402, // mov r1, #0x0200_0000
        0xE281_1B0E, // add r1, r1, #0x3800
        0xE3A0_2000, // mov r2, #0
        0xE581_2000, // str r2, [r1]
        0xE591_0000, // loop: ldr r0, [r1]
        0xE350_0001, // cmp r0, #1
        0x1AFF_FFFC, // bne loop (0x10)
        0xEAFF_FFFE, // b .
    ];
    let mut interp = build_emu(Interpreter, &code, &[]);
    let mut jit = build_emu(Jit, &code, &[]);
    for _ in 0..2 {
        interp.run();
        jit.run();
        assert_arm9_regs_eq(&interp, &jit, &[0, 1, 2]);
        assert_eq!(jit.arm9.regs().gprs[0], 0);
    }
}

#[test]
fn arm9_perf_comparison() {
    // 100,000 iterations of: subs r0, r0, #1; add r1, r1, #3; bne loop
    let code = [
        0xE3A0_0801, // mov r0, #0x10000 (65536)
        0xE3A0_1000, // mov r1, #0
        0xE250_0001, // subs r0, r0, #1
        0xE281_1003, // add r1, r1, #3
        0x1AFF_FFFC, // bne -2 (0x08)
        0xEAFF_FFFE, // b .
    ];

    let t0 = Instant::now();
    let mut interp = build_emu(Interpreter, &code, &[]);
    for _ in 0..8 {
        interp.run();
    }
    let dt_interp = t0.elapsed();

    let t1 = Instant::now();
    let mut jit = build_emu(Jit, &code, &[]);
    for _ in 0..8 {
        jit.run();
    }
    let dt_jit = t1.elapsed();

    assert_arm9_regs_eq(&interp, &jit, &[0, 1]);
    println!(
        "65536-iter ARM9 loop: Interpreter={:?}, JIT={:?}",
        dt_interp, dt_jit
    );
}
