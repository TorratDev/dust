//! `dust-switch`: Nintendo Switch (`NX`) HLE emulator core.

pub mod audio;
pub mod core;
pub mod cpu;
pub mod gpu;
pub mod hle;
pub mod loader;

pub use core::{NxConfig, NxCore};
pub use cpu::jit::pptc::PptcCache;
pub use cpu::jit::CpuMode;
pub use cpu::nce::{
    encode_aarch64_b, encode_aarch64_bl, NceBackend, NceScanner, NceTrampolineTable,
    TrapDescriptor, TrapKind,
};
pub use cpu::state::{Arm64State, StepOutcome};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::interp::int::step_instruction;
    #[cfg(feature = "jit")]
    use crate::cpu::jit::Arm64Jit;
    use crate::cpu::state::MemoryBus64;
    use crate::hle::services::hid::HID_SHARED_MEM_ADDR;
    use emu_api::{Buttons, ConsoleCore, ConsoleKind, FrameBuffer, FrameOutcome, InputState, Stick};

    struct FlatBus64 {
        mem: Vec<u8>,
    }

    impl FlatBus64 {
        fn new(size: usize) -> Self {
            FlatBus64 { mem: vec![0; size] }
        }
        fn load_words(&mut self, addr: usize, words: &[u32]) {
            for (i, &w) in words.iter().enumerate() {
                let off = addr + i * 4;
                self.mem[off..off + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
    }

    impl MemoryBus64 for FlatBus64 {
        fn read8(&mut self, addr: u64) -> u8 {
            self.mem.get(addr as usize).copied().unwrap_or(0)
        }
        fn read16(&mut self, addr: u64) -> u16 {
            let a = addr as usize;
            u16::from_le_bytes(self.mem[a..a + 2].try_into().unwrap_or([0; 2]))
        }
        fn read32(&mut self, addr: u64) -> u32 {
            let a = addr as usize;
            u32::from_le_bytes(self.mem[a..a + 4].try_into().unwrap_or([0; 4]))
        }
        fn read64(&mut self, addr: u64) -> u64 {
            let a = addr as usize;
            u64::from_le_bytes(self.mem[a..a + 8].try_into().unwrap_or([0; 8]))
        }
        fn write8(&mut self, addr: u64, val: u8) {
            if let Some(b) = self.mem.get_mut(addr as usize) {
                *b = val;
            }
        }
        fn write16(&mut self, addr: u64, val: u16) {
            let a = addr as usize;
            if a + 2 <= self.mem.len() {
                self.mem[a..a + 2].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn write32(&mut self, addr: u64, val: u32) {
            let a = addr as usize;
            if a + 4 <= self.mem.len() {
                self.mem[a..a + 4].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn write64(&mut self, addr: u64, val: u64) {
            let a = addr as usize;
            if a + 8 <= self.mem.len() {
                self.mem[a..a + 8].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn fetch32(&mut self, addr: u64) -> u32 {
            self.read32(addr)
        }
    }

    pub fn make_test_nro(code_words: &[u32]) -> Vec<u8> {
        let header_size = 0x80usize;
        let text_size = ((code_words.len() * 4) + 0xFFF) & !0xFFF;
        let text_size = text_size.max(0x1000);
        let nro_size = header_size + text_size;
        let mut rom = vec![0u8; nro_size];
        rom[0x10..0x14].copy_from_slice(b"NRO0");
        rom[0x18..0x1C].copy_from_slice(&(nro_size as u32).to_le_bytes());
        rom[0x20..0x24].copy_from_slice(&(header_size as u32).to_le_bytes());
        rom[0x24..0x28].copy_from_slice(&(text_size as u32).to_le_bytes());
        for (i, &w) in code_words.iter().enumerate() {
            let off = header_size + i * 4;
            rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
        }
        rom
    }

    #[cfg(feature = "jit")]
    #[test]
    fn jit_matches_interpreter_on_aarch64_alu_and_branch() {
        let code = [
            0xD280_0140, // MOVZ X0, #10
            0xD280_0281, // MOVZ X1, #20
            0x8B01_0002, // ADD X2, X0, X1  -> 30
            0x9100_1442, // ADD X2, X2, #5  -> 35
            0xCB00_0043, // SUB X3, X2, X0  -> 25
            0xEA01_0064, // AND X4, X3, X1  -> 25 & 20 = 16
            0x1400_0002, // B +8 (skip next)
            0xD280_0FE0, // MOVZ X0, #127 (skipped)
            0xD420_0000, // BRK #0
        ];

        let mut bus_interp = FlatBus64::new(0x4000);
        bus_interp.load_words(0, &code);
        let mut cpu_interp = Arm64State::new();
        loop {
            if step_instruction(&mut cpu_interp, &mut bus_interp) != StepOutcome::Continue {
                break;
            }
        }

        let mut bus_jit = FlatBus64::new(0x4000);
        bus_jit.load_words(0, &code);
        let mut cpu_jit = Arm64State::new();
        let mut jit = Arm64Jit::new().unwrap();
        let (out, _) = jit.run_cycles(&mut cpu_jit, &mut bus_jit, 100);
        assert_eq!(out, StepOutcome::Halted);

        assert_eq!(cpu_jit.x[0], cpu_interp.x[0]);
        assert_eq!(cpu_jit.x[1], cpu_interp.x[1]);
        assert_eq!(cpu_jit.x[2], cpu_interp.x[2]);
        assert_eq!(cpu_jit.x[3], cpu_interp.x[3]);
        assert_eq!(cpu_jit.x[4], cpu_interp.x[4]);
        assert_eq!(cpu_jit.x[2], 35);
        assert_eq!(cpu_jit.x[3], 25);
        assert_eq!(cpu_jit.x[4], 16);
    }

    #[test]
    fn neon_vector_fadd_and_add_4s() {
        let mut bus = FlatBus64::new(0x1000);
        let mut cpu = Arm64State::new();
        cpu.v[0] = (10u128) | (20u128 << 32) | (30u128 << 64) | (40u128 << 96);
        cpu.v[1] = (1u128) | (2u128 << 32) | (3u128 << 64) | (4u128 << 96);
        // ADD V2.4S, V0.4S, V1.4S: 0x4EA1_8402
        bus.load_words(0, &[0x4EA1_8402]);
        assert_eq!(step_instruction(&mut cpu, &mut bus), StepOutcome::Continue);
        assert_eq!(cpu.v[2] as u32, 11);
        assert_eq!((cpu.v[2] >> 32) as u32, 22);
        assert_eq!((cpu.v[2] >> 64) as u32, 33);
        assert_eq!((cpu.v[2] >> 96) as u32, 44);
    }

    #[test]
    fn boot_nro_hid_svc_and_savestate_round_trip() {
        // Simple NRO program:
        // 0: MOVZ X0, #0x4000
        // 4: MOVK X0, #0x1800, LSL #16 -> X0 = 0x18004000? Wait, HID_SHARED_MEM_ADDR = 0x18000000
        // Let's read HID_SHARED_MEM_ADDR+8 (buttons) into X2, then SVC #0x27 (OutputDebugString) or BRK
        let code = [
            0xD280_0000, // MOVZ X0, #0
            0xF2A3_0000, // MOVK X0, #0x1800, LSL #16 -> X0 = 0x1800_0000
            0xF940_0402, // LDR X2, [X0, #8] (nx_buttons)
            0xD400_00E1, // SVC #0x07 (ExitProcess)
        ];
        let nro = make_test_nro(&code);
        let mut core = NxCore::from_bytes(
            nro,
            NxConfig {
                cpu_mode: CpuMode::Interpreter,
                ..Default::default()
            },
        )
        .unwrap();

        let state_before = core.save_state().unwrap();

        let input = InputState {
            buttons: Buttons::A | Buttons::START,
            left_stick: Stick { x: 1000, y: -500 },
            ..Default::default()
        };
        core.set_input(&input);

        let mut fb = FrameBuffer::for_console(ConsoleKind::Nx);
        let outcome = core.run_frame(&mut fb).unwrap();
        assert_eq!(outcome, FrameOutcome::Shutdown);
        assert_eq!(core.cpu.x[0], HID_SHARED_MEM_ADDR);
        // A = bit 0, START (Plus) = bit 10
        assert_eq!(core.cpu.x[2], (1 << 0) | (1 << 10));

        core.load_state(&state_before).unwrap();
        assert!(!core.kernel.process_exited);
        assert_eq!(core.cpu.pc, core.entry_point());
    }

    #[test]
    fn pptc_disk_cache_round_trip() {
        let tmp = std::env::temp_dir().join("dust_switch_pptc_test");
        let _ = std::fs::remove_dir_all(&tmp);

        let mut cache = PptcCache::new(0x0100_1234, 0xDEAD_BEEF, Some(&tmp));
        cache.record_block(0x0800_0080, 12);
        cache.record_block(0x0800_0080, 12);
        cache.record_block(0x0800_0100, 5);
        cache.save_to_disk().unwrap();

        let loaded = PptcCache::load_from_disk(&tmp, 0x0100_1234, 0xDEAD_BEEF).unwrap();
        let hot = loaded.hot_pcs(2);
        assert_eq!(hot, vec![0x0800_0080]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn nce_scanner_detects_svc_and_mrs() {
        let words = [
            0xD280_0000, // MOVZ X0, #0
            0xD400_0421, // SVC #0x21
            0xD53B_D060, // MRS X0, TPIDRRO_EL0 (sysreg 0x5E83 -> (0x5E83 << 5) | 0xD5300000 = 0xD53BD060)
        ];
        let traps = NceScanner::scan_text(0x0800_0000, &words);
        assert_eq!(traps.len(), 2);
        assert_eq!(traps[0].kind, TrapKind::Svc(0x21));
        assert_eq!(traps[1].kind, TrapKind::MrsTpidrro);
    }

    #[test]
    fn savestate_preserves_memory_region_kinds() {
        use crate::hle::kernel::{HEAP_BASE_ADDR, MAIN_SP};
        use crate::loader::nro::CODE_BASE;
        use horizon_hle::{MemoryRegionKind, PagePerms, PAGE_SIZE};

        let nro = make_test_nro(&[0xD420_0000]); // BRK #0
        let mut core = NxCore::from_bytes(
            nro,
            NxConfig {
                cpu_mode: CpuMode::Interpreter,
                ..Default::default()
            },
        )
        .unwrap();

        let stack_page = MAIN_SP - PAGE_SIZE as u64;
        let linear_addr = 0x3000_0000u64;
        core.kernel
            .mem
            .map(HEAP_BASE_ADDR, PAGE_SIZE, PagePerms::RW, MemoryRegionKind::Heap)
            .unwrap();
        core.kernel
            .mem
            .map(linear_addr, PAGE_SIZE, PagePerms::RW, MemoryRegionKind::Linear)
            .unwrap();
        core.kernel.mem.write(HEAP_BASE_ADDR, &[0xAB]).unwrap();
        core.kernel.mem.write(linear_addr, &[0xCD]).unwrap();

        let state = core.save_state().unwrap();

        // Unmap all four regions so load_state must recreate them using serialized kind tags.
        core.kernel.mem.unmap(CODE_BASE, PAGE_SIZE).unwrap();
        core.kernel.mem.unmap(HEAP_BASE_ADDR, PAGE_SIZE).unwrap();
        core.kernel.mem.unmap(linear_addr, PAGE_SIZE).unwrap();
        core.kernel.mem.unmap(stack_page, PAGE_SIZE).unwrap();

        core.load_state(&state).unwrap();

        assert_eq!(core.kernel.mem.query(CODE_BASE).unwrap().kind, MemoryRegionKind::Code);
        assert_eq!(core.kernel.mem.query(HEAP_BASE_ADDR).unwrap().kind, MemoryRegionKind::Heap);
        assert_eq!(core.kernel.mem.query(linear_addr).unwrap().kind, MemoryRegionKind::Linear);
        assert_eq!(core.kernel.mem.query(stack_page).unwrap().kind, MemoryRegionKind::Stack);
        assert_eq!(core.read_memory(HEAP_BASE_ADDR, 1), vec![0xAB]);
        assert_eq!(core.read_memory(linear_addr, 1), vec![0xCD]);
    }

    #[test]
    fn nro_aset_loads_romfs_from_offset_0x28() {
        let make_romfs = |file_name: &str, payload: &[u8]| -> Vec<u8> {
            let name = file_name.as_bytes();
            let file_meta_size = 0x20 + name.len();
            let data_off = 0x50 + 0x18 + file_meta_size;
            let mut buf = vec![0u8; data_off + payload.len()];
            buf[0x00..0x08].copy_from_slice(&0x50u64.to_le_bytes());
            buf[0x18..0x20].copy_from_slice(&0x50u64.to_le_bytes());
            buf[0x20..0x28].copy_from_slice(&0x18u64.to_le_bytes());
            buf[0x38..0x40].copy_from_slice(&0x68u64.to_le_bytes());
            buf[0x40..0x48].copy_from_slice(&(file_meta_size as u64).to_le_bytes());
            buf[0x48..0x50].copy_from_slice(&(data_off as u64).to_le_bytes());
            // Root directory entry at 0x50
            buf[0x54..0x58].copy_from_slice(&u32::MAX.to_le_bytes());
            buf[0x58..0x5C].copy_from_slice(&u32::MAX.to_le_bytes());
            buf[0x5C..0x60].copy_from_slice(&0u32.to_le_bytes());
            buf[0x64..0x68].copy_from_slice(&0u32.to_le_bytes());
            // Single file entry at 0x68
            buf[0x6C..0x70].copy_from_slice(&u32::MAX.to_le_bytes());
            buf[0x70..0x78].copy_from_slice(&0u64.to_le_bytes());
            buf[0x78..0x80].copy_from_slice(&(payload.len() as u64).to_le_bytes());
            buf[0x84..0x88].copy_from_slice(&(name.len() as u32).to_le_bytes());
            buf[0x88..0x88 + name.len()].copy_from_slice(name);
            buf[data_off..].copy_from_slice(payload);
            buf
        };

        let mut nro = make_test_nro(&[0xD420_0000]);
        let nacp_decoy = make_romfs("wrong.txt", b"nacp");
        let real_romfs = make_romfs("ok.txt", b"hello");
        let nacp_off = 0x38usize;
        let romfs_off = nacp_off + nacp_decoy.len();

        let mut aset = vec![0u8; romfs_off + real_romfs.len()];
        aset[0x00..0x04].copy_from_slice(b"ASET");
        aset[0x18..0x20].copy_from_slice(&(nacp_off as u64).to_le_bytes());
        aset[0x20..0x28].copy_from_slice(&(nacp_decoy.len() as u64).to_le_bytes());
        aset[0x28..0x30].copy_from_slice(&(romfs_off as u64).to_le_bytes());
        aset[0x30..0x38].copy_from_slice(&(real_romfs.len() as u64).to_le_bytes());
        aset[nacp_off..romfs_off].copy_from_slice(&nacp_decoy);
        aset[romfs_off..].copy_from_slice(&real_romfs);
        nro.extend_from_slice(&aset);

        let mut mem = horizon_hle::VirtualMemory::new();
        let loaded = crate::loader::nro::load_nro(&nro, &mut mem).unwrap();
        let romfs = loaded.romfs.expect("ASET RomFS should be parsed");
        assert_eq!(romfs.get("/ok.txt"), Some(b"hello".as_slice()));
        assert_eq!(romfs.get("/wrong.txt"), None);
    }
}
