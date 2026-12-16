//! `CtrCore`: top-level Nintendo 3DS console core implementing `emu_api::ConsoleCore`.

use crate::cpu::interp::run_cycles as interp_run_cycles;
use crate::cpu::jit::{Arm11Jit, CpuMode};
use crate::cpu::state::{Arm11State, MemoryBus};
use crate::hle::kernel::{Kernel, MAIN_SP, TLS_BASE_ADDR};
use crate::loader::load_rom_bytes;
use emu_api::{
    AudioSink, ConsoleCore, ConsoleKind, CoreError, CoreResult, FrameBuffer, FrameOutcome,
    InputState, NullAudioSink, RomMetadata, ScreenLayout,
};
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};
use std::path::{Path, PathBuf};

const SAVESTATE_MAGIC: &[u8; 4] = b"D3DS";
const DEFAULT_CYCLES_PER_FRAME: u64 = 100_000;

#[derive(Clone, Debug)]
pub struct CtrConfig {
    pub cpu_mode: CpuMode,
    pub save_root: Option<PathBuf>,
    pub cycles_per_frame: u64,
}

impl Default for CtrConfig {
    fn default() -> Self {
        CtrConfig {
            cpu_mode: CpuMode::Jit,
            save_root: None,
            cycles_per_frame: DEFAULT_CYCLES_PER_FRAME,
        }
    }
}

struct KernelBus<'a> {
    mem: &'a mut VirtualMemory,
    dirty_addrs: Vec<(u32, usize)>,
}

impl<'a> KernelBus<'a> {
    fn new(mem: &'a mut VirtualMemory) -> Self {
        KernelBus {
            mem,
            dirty_addrs: Vec::new(),
        }
    }
}

impl MemoryBus for KernelBus<'_> {
    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        let mut b = [0u8; 1];
        let _ = self.mem.read(addr as u64, &mut b);
        b[0]
    }

    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        let mut b = [0u8; 2];
        let _ = self.mem.read(addr as u64, &mut b);
        u16::from_le_bytes(b)
    }

    #[inline]
    fn read32(&mut self, addr: u32) -> u32 {
        self.mem.read_u32(addr as u64).unwrap_or(0)
    }

    #[inline]
    fn write8(&mut self, addr: u32, val: u8) {
        if self.mem.write(addr as u64, &[val]).is_ok() {
            self.dirty_addrs.push((addr, 1));
        }
    }

    #[inline]
    fn write16(&mut self, addr: u32, val: u16) {
        if self.mem.write(addr as u64, &val.to_le_bytes()).is_ok() {
            self.dirty_addrs.push((addr, 2));
        }
    }

    #[inline]
    fn write32(&mut self, addr: u32, val: u32) {
        if self.mem.write_u32(addr as u64, val).is_ok() {
            self.dirty_addrs.push((addr, 4));
        }
    }

    #[inline]
    fn fetch16(&mut self, addr: u32) -> u16 {
        let mut b = [0u8; 2];
        let _ = self.mem.fetch_code(addr as u64, &mut b);
        u16::from_le_bytes(b)
    }

    #[inline]
    fn fetch32(&mut self, addr: u32) -> u32 {
        let mut b = [0u8; 4];
        let _ = self.mem.fetch_code(addr as u64, &mut b);
        u32::from_le_bytes(b)
    }
}

pub struct CtrCore {
    rom_bytes: Vec<u8>,
    config: CtrConfig,
    pub cpu: Arm11State,
    jit: Option<Arm11Jit>,
    pub kernel: Kernel,
    input: InputState,
    audio_sink: Box<dyn AudioSink>,
    metadata: Option<RomMetadata>,
    entry_point: u32,
}

impl CtrCore {
    pub fn from_path(path: &Path, config: CtrConfig) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("failed to read ROM: {e}"))?;
        Self::from_bytes(bytes, config)
    }

    pub fn from_bytes(rom_bytes: Vec<u8>, config: CtrConfig) -> Result<Self, String> {
        let mut temp_mem = VirtualMemory::new();
        let loaded = load_rom_bytes(&rom_bytes, &mut temp_mem)?;
        let mut kernel = Kernel::new(loaded.title_id, loaded.romfs, config.save_root.clone())?;

        // Load ROM into the kernel's VirtualMemory
        let loaded = load_rom_bytes(&rom_bytes, &mut kernel.mem)?;

        let mut cpu = Arm11State::new();
        cpu.r[13] = MAIN_SP;
        cpu.r[15] = loaded.entry_point & !1;
        cpu.set_thumb((loaded.entry_point & 1) != 0);
        cpu.tls_base = TLS_BASE_ADDR;

        let jit = match config.cpu_mode {
            CpuMode::Jit => Some(Arm11Jit::new()?),
            CpuMode::Interpreter => None,
        };

        Ok(CtrCore {
            rom_bytes,
            config,
            cpu,
            jit,
            kernel,
            input: InputState::default(),
            audio_sink: Box::new(NullAudioSink::new(32_728)),
            metadata: loaded.metadata,
            entry_point: loaded.entry_point,
        })
    }

    pub fn set_audio_sink(&mut self, sink: Box<dyn AudioSink>) {
        self.audio_sink = sink;
    }

    pub fn entry_point(&self) -> u32 {
        self.entry_point
    }
}

impl ConsoleCore for CtrCore {
    fn console_kind(&self) -> ConsoleKind {
        ConsoleKind::Ctr
    }

    fn screen_layout(&self) -> ScreenLayout {
        ScreenLayout::CTR
    }

    fn set_input(&mut self, input: &InputState) {
        self.input = *input;
    }

    fn run_frame(&mut self, fb: &mut FrameBuffer) -> CoreResult<FrameOutcome> {
        if self.kernel.exited || self.cpu.halted != 0 {
            return Ok(FrameOutcome::Shutdown);
        }

        if fb.layout != ScreenLayout::CTR {
            fb.resize(ScreenLayout::CTR);
        }

        self.kernel.hid.update_shared_memory(&self.input, &mut self.kernel.mem);

        let budget = self.config.cycles_per_frame;
        let start = self.cpu.cycles;

        while self.cpu.cycles - start < budget && !self.kernel.exited && self.cpu.halted == 0 {
            let rem = budget - (self.cpu.cycles - start);
            let slice = rem.min(4096);
            {
                let mut bus = KernelBus::new(&mut self.kernel.mem);
                if let Some(jit) = &mut self.jit {
                    jit.run_cycles(&mut self.cpu, &mut bus, slice);
                    for (addr, sz) in bus.dirty_addrs.drain(..) {
                        jit.invalidate_addr(addr, sz);
                    }
                } else {
                    interp_run_cycles(&mut self.cpu, &mut bus, slice);
                }
            }
            if self.cpu.has_pending_svc != 0 {
                self.kernel.handle_svc(&mut self.cpu);
                if let Some(jit) = &mut self.jit {
                    jit.invalidate_all();
                }
            }
        }

        self.kernel.gsp.process_gx_command_queue(&mut self.kernel.mem);
        self.kernel.signal_vblank();
        self.kernel.dsp.step_frame(&self.kernel.mem, &mut *self.audio_sink);
        self.kernel.gsp.present_to_framebuffer(&self.kernel.mem, fb);

        if self.kernel.exited {
            Ok(FrameOutcome::Shutdown)
        } else {
            Ok(FrameOutcome::Finished)
        }
    }

    fn reset(&mut self) -> CoreResult<()> {
        let mut new_core =
            Self::from_bytes(self.rom_bytes.clone(), self.config.clone()).map_err(CoreError::InvalidState)?;
        std::mem::swap(&mut self.cpu, &mut new_core.cpu);
        std::mem::swap(&mut self.jit, &mut new_core.jit);
        std::mem::swap(&mut self.kernel, &mut new_core.kernel);
        self.entry_point = new_core.entry_point;
        Ok(())
    }

    fn save_state(&mut self) -> CoreResult<Vec<u8>> {
        let mut out = Vec::new();
        out.extend_from_slice(SAVESTATE_MAGIC);
        out.extend_from_slice(&1u32.to_le_bytes()); // version
        for &r in &self.cpu.r {
            out.extend_from_slice(&r.to_le_bytes());
        }
        out.extend_from_slice(&self.cpu.cpsr.to_le_bytes());
        out.extend_from_slice(&self.cpu.tls_base.to_le_bytes());
        out.extend_from_slice(&self.cpu.tpidrurw.to_le_bytes());
        for &s in &self.cpu.vfp_s {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out.extend_from_slice(&self.cpu.fpscr.to_le_bytes());
        out.extend_from_slice(&self.cpu.cycles.to_le_bytes());

        // Snapshot mapped pages (0x0010_0000..0x2000_0000)
        let mut pages = Vec::new();
        let mut addr = 0x0010_0000u64;
        while addr < 0x2000_0000 {
            if let Some(info) = self.kernel.mem.query(addr) {
                let mut page_data = [0u8; PAGE_SIZE];
                if self.kernel.mem.read(addr, &mut page_data).is_ok() {
                    pages.push((addr, info.perms.bits(), info.kind as u8, page_data));
                }
            }
            addr += PAGE_SIZE as u64;
        }
        out.extend_from_slice(&(pages.len() as u32).to_le_bytes());
        for (p_addr, perms, kind, data) in pages {
            out.extend_from_slice(&p_addr.to_le_bytes());
            out.push(perms);
            out.push(kind);
            out.extend_from_slice(&data);
        }
        Ok(out)
    }

    fn load_state(&mut self, data: &[u8]) -> CoreResult<()> {
        if data.len() < 8 || &data[0..4] != SAVESTATE_MAGIC {
            return Err(CoreError::SavestateFailed("invalid 3DS savestate magic".to_string()));
        }
        let mut off = 8usize;
        let read_u32 = |d: &[u8], o: &mut usize| -> CoreResult<u32> {
            let s = d
                .get(*o..*o + 4)
                .ok_or_else(|| CoreError::SavestateFailed("truncated savestate".to_string()))?;
            *o += 4;
            Ok(u32::from_le_bytes(s.try_into().unwrap()))
        };
        let read_u64 = |d: &[u8], o: &mut usize| -> CoreResult<u64> {
            let s = d
                .get(*o..*o + 8)
                .ok_or_else(|| CoreError::SavestateFailed("truncated savestate".to_string()))?;
            *o += 8;
            Ok(u64::from_le_bytes(s.try_into().unwrap()))
        };

        for r in &mut self.cpu.r {
            *r = read_u32(data, &mut off)?;
        }
        self.cpu.cpsr = read_u32(data, &mut off)?;
        self.cpu.tls_base = read_u32(data, &mut off)?;
        self.cpu.tpidrurw = read_u32(data, &mut off)?;
        for s in &mut self.cpu.vfp_s {
            *s = read_u32(data, &mut off)?;
        }
        self.cpu.fpscr = read_u32(data, &mut off)?;
        self.cpu.cycles = read_u64(data, &mut off)?;

        let page_count = read_u32(data, &mut off)? as usize;
        for _ in 0..page_count {
            let p_addr = read_u64(data, &mut off)?;
            let perms_bits = *data
                .get(off)
                .ok_or_else(|| CoreError::SavestateFailed("truncated page".to_string()))?;
            let _kind = *data
                .get(off + 1)
                .ok_or_else(|| CoreError::SavestateFailed("truncated page".to_string()))?;
            off += 2;
            let page_data = data
                .get(off..off + PAGE_SIZE)
                .ok_or_else(|| CoreError::SavestateFailed("truncated page data".to_string()))?;
            off += PAGE_SIZE;
            if self.kernel.mem.query(p_addr).is_none() {
                let perms = PagePerms::from_bits_truncate(perms_bits);
                let _ = self.kernel.mem.map(p_addr, PAGE_SIZE, perms, MemoryRegionKind::Heap);
            }
            let _ = self.kernel.mem.write_kernel(p_addr, page_data);
        }
        if let Some(jit) = &mut self.jit {
            jit.invalidate_all();
        }
        Ok(())
    }

    fn rom_metadata(&self) -> Option<&RomMetadata> {
        self.metadata.as_ref()
    }

    fn read_memory(&self, addr: u64, len: usize) -> CoreResult<Vec<u8>> {
        let mut out = vec![0u8; len];
        let _ = self.kernel.mem.read(addr, &mut out);
        Ok(out)
    }

    fn write_memory(&mut self, addr: u64, data: &[u8]) -> CoreResult<()> {
        self.kernel
            .mem
            .write_kernel(addr, data)
            .map_err(|e| CoreError::InvalidState(format!("{e:?}")))
    }
}
