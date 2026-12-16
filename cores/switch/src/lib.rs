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
}
