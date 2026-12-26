pub mod audio;
pub mod core;
pub mod cpu;
pub mod hle;
pub mod loader;

pub use core::{CtrConfig, CtrCore};
#[cfg(feature = "jit")]
pub use cpu::Arm11Jit;
pub use cpu::{Arm11State, CpuMode};
pub use emu_api::{ConsoleCore, ConsoleKind, FrameBuffer, FrameOutcome, InputState};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{decode_adpcm_block, DspBackend, DspFormat, HleDsp};
    use crate::cpu::interp::run_cycles as interp_run_cycles;
    use crate::cpu::state::MemoryBus;
    use crate::hle::fs::{ArchiveId, FsState};
    use crate::hle::services::stubs::{handle_stub_service, is_stub_service};
    use emu_api::{AudioSink, Buttons};
    use horizon_hle::{CtrIpcBuffer, MemoryRegionKind, PagePerms, ResultCode, VirtualMemory, PAGE_SIZE};

    struct FlatBus {
        mem: Vec<u8>,
    }

    impl FlatBus {
        fn new(size: usize) -> Self {
            FlatBus { mem: vec![0; size] }
        }
        fn load_words(&mut self, addr: u32, words: &[u32]) {
            for (i, &w) in words.iter().enumerate() {
                let off = addr as usize + i * 4;
                self.mem[off..off + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
    }

    impl MemoryBus for FlatBus {
        fn read8(&mut self, addr: u32) -> u8 {
            self.mem.get(addr as usize).copied().unwrap_or(0)
        }
        fn read16(&mut self, addr: u32) -> u16 {
            let a = addr as usize;
            u16::from_le_bytes([self.mem[a], self.mem[a + 1]])
        }
        fn read32(&mut self, addr: u32) -> u32 {
            let a = addr as usize;
            u32::from_le_bytes(self.mem[a..a + 4].try_into().unwrap())
        }
        fn write8(&mut self, addr: u32, val: u8) {
            if let Some(s) = self.mem.get_mut(addr as usize) {
                *s = val;
            }
        }
        fn write16(&mut self, addr: u32, val: u16) {
            let a = addr as usize;
            self.mem[a..a + 2].copy_from_slice(&val.to_le_bytes());
        }
        fn write32(&mut self, addr: u32, val: u32) {
            let a = addr as usize;
            self.mem[a..a + 4].copy_from_slice(&val.to_le_bytes());
        }
        fn fetch16(&mut self, addr: u32) -> u16 {
            self.read16(addr)
        }
        fn fetch32(&mut self, addr: u32) -> u32 {
            self.read32(addr)
        }
    }

    #[test]
    fn armv6k_media_exclusive_and_vfpv2_interpreter() {
        let mut bus = FlatBus::new(0x10000);
        let mut cpu = Arm11State::new();
        cpu.r[0] = 0x1234_5678;
        cpu.r[1] = 0x0000_1000; // address for LDREX/STREX
        cpu.vfp_write_f32(0, 1.5);
        cpu.vfp_write_f32(1, 2.25);

        let code = [
            // REV r2, r0 -> 0xE6BF_2F30
            0xE6BF_2F30,
            // UXTB r3, r0 -> 0xE6EF_3070
            0xE6EF_3070,
            // LDREX r4, [r1] -> 0xE191_4F9F
            0xE191_4F9F,
            // STREX r5, r2, [r1] -> 0xE181_5F92
            0xE181_5F92,
            // VADD.F32 s2, s0, s1
            0xEE30_1A20,
            // BKPT #0 -> 0xE120_0070
            0xE120_0070,
        ];
        bus.write32(0x1000, 0xCAFE_BABE);
        bus.load_words(0x0100, &code);
        cpu.r[15] = 0x0100;

        interp_run_cycles(&mut cpu, &mut bus, 100);
        assert_eq!(cpu.r[2], 0x7856_3412);
        assert_eq!(cpu.r[3], 0x78);
        assert_eq!(cpu.r[4], 0xCAFE_BABE);
        assert_eq!(cpu.r[5], 0); // STREX succeeded
        assert_eq!(bus.read32(0x1000), 0x7856_3412);
        assert!((cpu.vfp_read_f32(2) - 3.75).abs() < 1e-6);
    }

    #[cfg(feature = "jit")]
    #[test]
    fn differential_jit_vs_interpreter_arm_thumb_vfp_and_invalidation() {
        let mut bus_interp = FlatBus::new(0x10000);
        let mut bus_jit = FlatBus::new(0x10000);

        let code = [
            // MOV r0, #0
            0xE3A0_0000,
            // MOV r1, #1
            0xE3A0_1001,
            // loop (0x0108): ADD r0, r0, r1
            0xE080_0001,
            // ADD r1, r1, #1
            0xE281_1001,
            // CMP r1, #11
            0xE351_000B,
            // BNE loop
            0x1AFF_FFFB,
            // MOV r2, #0x2000
            0xE3A0_2A02,
            // STR r0, [r2, #0]
            0xE582_0000,
            // VMUL.F32 s2, s0, s1 (s2 = s0 * s1)
            0xEE20_1A20,
            // BKPT
            0xE120_0070,
        ];
        bus_interp.load_words(0x0100, &code);
        bus_jit.load_words(0x0100, &code);

        let mut cpu_i = Arm11State::new();
        cpu_i.r[15] = 0x0100;
        cpu_i.vfp_write_f32(0, 3.0);
        cpu_i.vfp_write_f32(1, 4.5);

        let mut cpu_j = cpu_i.clone();

        interp_run_cycles(&mut cpu_i, &mut bus_interp, 500);

        let mut jit = Arm11Jit::new().expect("Arm11Jit::new");
        jit.run_cycles(&mut cpu_j, &mut bus_jit, 500);

        assert_eq!(cpu_i.r[0], 55);
        assert_eq!(cpu_j.r[0], cpu_i.r[0]);
        assert_eq!(bus_jit.read32(0x2000), bus_interp.read32(0x2000));
        assert!((cpu_j.vfp_read_f32(2) - 13.5).abs() < 1e-6);

        // Code invalidation test: overwrite MOV r0, #0 with MOV r0, #99 at 0x0100
        bus_jit.write32(0x0100, 0xE3A0_0063);
        jit.invalidate_addr(0x0100, 4);
        let mut cpu_j2 = Arm11State::new();
        cpu_j2.r[15] = 0x0100;
        bus_jit.write32(0x0104, 0xE120_0070);
        jit.invalidate_addr(0x0104, 4);
        jit.run_cycles(&mut cpu_j2, &mut bus_jit, 50);
        assert_eq!(cpu_j2.r[0], 99);
    }

    fn build_minimal_3dsx(code_words: &[u32], rodata: &[u8], data: &[u8]) -> Vec<u8> {
        let code_bytes: Vec<u8> = code_words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let header_size = 0x2Cu16;
        let reloc_hdr_size = 0x08u16;
        let smdh_offset = header_size as usize
            + 3 * reloc_hdr_size as usize
            + code_bytes.len()
            + rodata.len()
            + data.len();
        let smdh_size = 0x36C0usize;
        let mut out = vec![0u8; smdh_offset + smdh_size];
        out[0..4].copy_from_slice(b"3DSX");
        out[4..6].copy_from_slice(&header_size.to_le_bytes());
        out[6..8].copy_from_slice(&reloc_hdr_size.to_le_bytes());
        out[0x10..0x14].copy_from_slice(&(code_bytes.len() as u32).to_le_bytes());
        out[0x14..0x18].copy_from_slice(&(rodata.len() as u32).to_le_bytes());
        out[0x18..0x1C].copy_from_slice(&(data.len() as u32).to_le_bytes());
        out[0x20..0x24].copy_from_slice(&(smdh_offset as u32).to_le_bytes());
        out[0x24..0x28].copy_from_slice(&(smdh_size as u32).to_le_bytes());

        let seg_start = header_size as usize + 3 * reloc_hdr_size as usize;
        out[seg_start..seg_start + code_bytes.len()].copy_from_slice(&code_bytes);
        out[seg_start + code_bytes.len()..seg_start + code_bytes.len() + rodata.len()]
            .copy_from_slice(rodata);
        out[seg_start + code_bytes.len() + rodata.len()..smdh_offset].copy_from_slice(data);

        let smdh = &mut out[smdh_offset..];
        smdh[0..4].copy_from_slice(b"SMDH");
        for (i, u) in "Homebrew3DS".encode_utf16().enumerate() {
            smdh[0x208 + i * 2..0x208 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn end_to_end_3dsx_homebrew_boot_input_and_framebuffer() {
        let code = [
            // r0 = 0x1000_0000 (HID shared mem)
            0xE3A0_0201,
            // r1 = [r0, #0x1C] (PAD current state)
            0xE590_101C,
            // TST r1, #1 (Button A)
            0xE311_0001,
            // r2 = 0x1F00_0000 (VRAM)
            0xE3A0_241F,
            // MOVNE r3, #0x00FF_0000 (G=255)
            0x13A0_38FF,
            // MOVEQ r3, #0x0100
            0x03A0_3C01,
            // ORR r3, r3, #0xFF (A=255)
            0xE383_30FF,
            // STR r3, [r2, #0x3BC] (top-left pixel x=0, y=0 -> col_y=239)
            0xE582_33BC,
            // r4 = 0x1000_4200 (GSP shared mem top FB info)
            0xE3A0_4201,
            0xE284_4B10,
            0xE284_4C02,
            // [r4 + 8] = 0x1F00_0000 (fb_addr_left)
            0xE584_2008,
            // r5 = 0x3C0 (240 * 4 = 960 stride)
            0xE3A0_5D0F,
            // [r4 + 0x10] = 960
            0xE584_5010,
            // SVC #0x03 (ExitProcess)
            0xEF00_0003,
        ];

        let rom = build_minimal_3dsx(&code, &[], &[]);
        let mut core = CtrCore::from_bytes(
            rom,
            CtrConfig {
                cpu_mode: CpuMode::Jit,
                ..Default::default()
            },
        )
        .expect("load 3dsx");

        assert_eq!(core.rom_metadata().unwrap().title, "Homebrew3DS");
        core.set_input(&InputState {
            buttons: Buttons::A,
            ..Default::default()
        });

        let mut fb = FrameBuffer::for_console(ConsoleKind::Ctr);
        let outcome = core.run_frame(&mut fb).expect("run_frame");
        assert_eq!(outcome, FrameOutcome::Shutdown);

        let top = fb.screen_pixels(0).unwrap();
        assert_eq!(top[0], 0xFF00_FF00);
    }

    #[test]
    fn elf_loader_boots_and_exits() {
        let mut elf = vec![0u8; 0x200];
        elf[0..4].copy_from_slice(b"\x7fELF");
        elf[4] = 1;
        elf[5] = 1;
        elf[0x12..0x14].copy_from_slice(&40u16.to_le_bytes());
        elf[0x18..0x1C].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        elf[0x1C..0x20].copy_from_slice(&0x34u32.to_le_bytes());
        elf[0x2A..0x2C].copy_from_slice(&0x20u16.to_le_bytes());
        elf[0x2C..0x2E].copy_from_slice(&1u16.to_le_bytes());

        elf[0x34..0x38].copy_from_slice(&1u32.to_le_bytes());
        elf[0x38..0x3C].copy_from_slice(&0x100u32.to_le_bytes());
        elf[0x3C..0x40].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        elf[0x44..0x48].copy_from_slice(&8u32.to_le_bytes());
        elf[0x48..0x4C].copy_from_slice(&8u32.to_le_bytes());
        elf[0x4C..0x50].copy_from_slice(&5u32.to_le_bytes());

        elf[0x100..0x104].copy_from_slice(&0xE3A0_002Au32.to_le_bytes());
        elf[0x104..0x108].copy_from_slice(&0xEF00_0003u32.to_le_bytes());

        let mut core = CtrCore::from_bytes(
            elf,
            CtrConfig {
                cpu_mode: CpuMode::Interpreter,
                ..Default::default()
            },
        )
        .expect("load elf");
        let mut fb = FrameBuffer::for_console(ConsoleKind::Ctr);
        let outcome = core.run_frame(&mut fb).expect("run_frame");
        assert_eq!(outcome, FrameOutcome::Shutdown);
        assert_eq!(core.cpu.r[0], 42);
    }

    #[test]
    fn ncch_decrypted_loads_and_encrypted_is_rejected() {
        let mut enc = vec![0u8; 0x600];
        enc[0x100..0x104].copy_from_slice(b"NCCH");
        let mut mem = VirtualMemory::new();
        let err = crate::loader::load_rom_bytes(&enc, &mut mem).unwrap_err();
        assert!(err.contains("encrypted"));

        let mut dec = vec![0u8; 0x1000];
        dec[0x100..0x104].copy_from_slice(b"NCCH");
        dec[0x108..0x110].copy_from_slice(&0x0004_0000_0012_3400u64.to_le_bytes());
        dec[0x180..0x184].copy_from_slice(&0x200u32.to_le_bytes());
        dec[0x188 + 7] = 0x04;
        dec[0x1A0..0x1A4].copy_from_slice(&(0x600u32 / 0x200).to_le_bytes());
        dec[0x1A4..0x1A8].copy_from_slice(&(0x800u32 / 0x200).to_le_bytes());

        dec[0x210..0x214].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        dec[0x214..0x218].copy_from_slice(&1u32.to_le_bytes());
        dec[0x218..0x21C].copy_from_slice(&4u32.to_le_bytes());

        dec[0x600..0x605].copy_from_slice(b".code");
        dec[0x608..0x60C].copy_from_slice(&0u32.to_le_bytes());
        dec[0x60C..0x610].copy_from_slice(&4u32.to_le_bytes());
        dec[0x800..0x804].copy_from_slice(&0xEF00_0003u32.to_le_bytes());

        let mut mem2 = VirtualMemory::new();
        let loaded = crate::loader::load_rom_bytes(&dec, &mut mem2).expect("load decrypted NCCH");
        assert_eq!(loaded.title_id, 0x0004_0000_0012_3400);
        assert_eq!(loaded.entry_point, 0x0010_0000);
        assert_eq!(mem2.read_u32(0x0010_0000), Ok(0xEF00_0003));
    }

    #[test]
    fn hle_dsp_adpcm_and_pcm16_mixing() {
        let mut yn1 = 0i16;
        let mut yn2 = 0i16;
        let coefs = [0i16; 16];
        let block = [0x02u8, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
        let mut decoded = Vec::new();
        decode_adpcm_block(&block, &coefs, &mut yn1, &mut yn2, &mut decoded);
        assert_eq!(decoded.len(), 14);
        assert!(decoded.iter().any(|&s| s != 0));

        struct CaptureSink(Vec<i16>);
        impl AudioSink for CaptureSink {
            fn push_samples(&mut self, stereo_i16: &[i16]) {
                self.0.extend_from_slice(stereo_i16);
            }
            fn sample_rate(&self) -> u32 {
                32_728
            }
        }

        let mut mem = VirtualMemory::new();
        mem.map(0x0800_0000, PAGE_SIZE, PagePerms::RW, MemoryRegionKind::Heap)
            .unwrap();
        for i in 0..546u32 {
            mem.write(0x0800_0000 + (i as u64) * 2, &(1000i16).to_le_bytes())
                .unwrap();
        }
        let mut dsp = HleDsp::new();
        dsp.voices[0].enabled = true;
        dsp.voices[0].format = DspFormat::Pcm16;
        dsp.voices[0].addr = 0x0800_0000;
        dsp.voices[0].sample_count = 546;

        let mut sink = CaptureSink(Vec::new());
        dsp.step_frame(&mem, &mut sink);
        assert_eq!(sink.0.len(), 546 * 2);
        assert_eq!(sink.0[0], 1000);
        assert_eq!(sink.0[1], 1000);
    }

    #[test]
    fn fs_user_savedata_extdata_persistence_and_stubs() {
        let temp_dir = std::env::temp_dir().join("dust_3ds_fs_test");
        let _ = std::fs::remove_dir_all(&temp_dir);

        {
            let mut fs = FsState::new(0x0004_0000_00AA_BB00, None, Some(temp_dir.clone()));
            let fid = fs.open_file(ArchiveId::SaveData, "/save.bin", true).unwrap();
            fs.write_file(fid, 0, b"SAVE_DATA_OK").unwrap();
            fs.close_file(fid);
        }

        let mut fs2 = FsState::new(0x0004_0000_00AA_BB00, None, Some(temp_dir.clone()));
        let fid2 = fs2.open_file(ArchiveId::SaveData, "/save.bin", false).unwrap();
        let read_back = fs2.read_file(fid2, 0, 12).unwrap();
        assert_eq!(&read_back, b"SAVE_DATA_OK");
        let _ = std::fs::remove_dir_all(&temp_dir);

        for name in ["am:u", "ac:u", "ptm:u", "ndm:u", "frd:u", "boss:u", "mic:u", "cam:u"] {
            assert!(is_stub_service(name));
            let mut buf = CtrIpcBuffer::new();
            buf.write_request(0x0005, &[], &[]);
            assert_eq!(handle_stub_service(name, &mut buf), ResultCode::OK);
            assert_eq!(buf.result_code(), ResultCode::OK);
        }
    }

    #[test]
    fn savestate_round_trip() {
        let code = [0xE3A0_002A, 0xEAFF_FFFE];
        let rom = build_minimal_3dsx(&code, &[], &[]);
        let mut core = CtrCore::from_bytes(
            rom,
            CtrConfig {
                cpu_mode: CpuMode::Interpreter,
                cycles_per_frame: 10,
                ..Default::default()
            },
        )
        .unwrap();
        let mut fb = FrameBuffer::for_console(ConsoleKind::Ctr);
        core.run_frame(&mut fb).unwrap();
        assert_eq!(core.cpu.r[0], 42);

        let state = core.save_state().unwrap();
        core.cpu.r[0] = 0;
        core.load_state(&state).unwrap();
        assert_eq!(core.cpu.r[0], 42);
    }
}
