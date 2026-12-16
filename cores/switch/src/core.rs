//! `NxCore`: top-level Nintendo Switch console core implementing `emu_api::ConsoleCore`.

use crate::cpu::interp::run_cycles as interp_run_cycles;
use crate::cpu::jit::pptc::{fnv1a_64, PptcCache};
use crate::cpu::jit::{Arm64Jit, CpuMode};
use crate::cpu::state::{Arm64State, MemoryBus64, StepOutcome};
use crate::hle::kernel::{Kernel, MAIN_SP, TLS_BASE_ADDR};
use crate::loader::keys::KeySet;
use crate::loader::load_rom_bytes;
use emu_api::{
    AudioSink, ConsoleCore, ConsoleKind, CoreError, CoreResult, FrameBuffer, FrameOutcome,
    InputState, NullAudioSink, RomMetadata, ScreenLayout,
};
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};
use maxwell_gpu::{SWITCH_HEIGHT, SWITCH_WIDTH};
use std::path::{Path, PathBuf};

const SAVESTATE_MAGIC: &[u8; 4] = b"DNX0";
const DEFAULT_CYCLES_PER_FRAME: u64 = 100_000;

#[derive(Clone, Debug)]
pub struct NxConfig {
    pub cpu_mode: CpuMode,
    pub save_root: Option<PathBuf>,
    pub pptc_dir: Option<PathBuf>,
    pub keys_path: Option<PathBuf>,
    pub cycles_per_frame: u64,
}

impl Default for NxConfig {
    fn default() -> Self {
        NxConfig {
            cpu_mode: CpuMode::Jit,
            save_root: None,
            pptc_dir: None,
            keys_path: None,
            cycles_per_frame: DEFAULT_CYCLES_PER_FRAME,
        }
    }
}

struct KernelBus64<'a> {
    mem: &'a mut VirtualMemory,
    dirty_addrs: Vec<(u64, usize)>,
}

impl<'a> KernelBus64<'a> {
    fn new(mem: &'a mut VirtualMemory) -> Self {
        KernelBus64 {
            mem,
            dirty_addrs: Vec::new(),
        }
    }
}

impl MemoryBus64 for KernelBus64<'_> {
    #[inline]
    fn read8(&mut self, addr: u64) -> u8 {
        let mut b = [0u8; 1];
        let _ = self.mem.read(addr, &mut b);
        b[0]
    }

    #[inline]
    fn read16(&mut self, addr: u64) -> u16 {
        let mut b = [0u8; 2];
        let _ = self.mem.read(addr, &mut b);
        u16::from_le_bytes(b)
    }

    #[inline]
    fn read32(&mut self, addr: u64) -> u32 {
        self.mem.read_u32(addr).unwrap_or(0)
    }

    #[inline]
    fn read64(&mut self, addr: u64) -> u64 {
        self.mem.read_u64(addr).unwrap_or(0)
    }

    #[inline]
    fn write8(&mut self, addr: u64, val: u8) {
        if self.mem.write(addr, &[val]).is_ok() {
            self.dirty_addrs.push((addr, 1));
        }
    }

    #[inline]
    fn write16(&mut self, addr: u64, val: u16) {
        if self.mem.write(addr, &val.to_le_bytes()).is_ok() {
            self.dirty_addrs.push((addr, 2));
        }
    }

    #[inline]
    fn write32(&mut self, addr: u64, val: u32) {
        if self.mem.write_u32(addr, val).is_ok() {
            self.dirty_addrs.push((addr, 4));
        }
    }

    #[inline]
    fn write64(&mut self, addr: u64, val: u64) {
        if self.mem.write_u64(addr, val).is_ok() {
            self.dirty_addrs.push((addr, 8));
        }
    }

    #[inline]
    fn fetch32(&mut self, addr: u64) -> u32 {
        let mut b = [0u8; 4];
        let _ = self.mem.fetch_code(addr, &mut b);
        u32::from_le_bytes(b)
    }
}

pub struct NxCore {
    rom_bytes: Vec<u8>,
    config: NxConfig,
    pub cpu: Arm64State,
    jit: Option<Arm64Jit>,
    pub kernel: Kernel,
    input: InputState,
    audio_sink: Box<dyn AudioSink>,
    metadata: Option<RomMetadata>,
    entry_point: u64,
    code_base: u64,
    code_size: u64,
}

impl NxCore {
    pub fn from_path(path: &Path, config: NxConfig) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("failed to read ROM: {e}"))?;
        Self::from_bytes(bytes, config)
    }

    pub fn from_bytes(rom_bytes: Vec<u8>, config: NxConfig) -> Result<Self, String> {
        let keys = match &config.keys_path {
            Some(p) => Some(KeySet::from_path(p)?),
            None => {
                let d = KeySet::load_default();
                if d.is_empty() {
                    None
                } else {
                    Some(d)
                }
            }
        };

        let mut temp_mem = VirtualMemory::new();
        let loaded = load_rom_bytes(&rom_bytes, &mut temp_mem, keys.as_ref())?;
        let mut kernel = Kernel::new(loaded.title_id, loaded.romfs, config.save_root.clone())?;
        let loaded = load_rom_bytes(&rom_bytes, &mut kernel.mem, keys.as_ref())?;

        let mut cpu = Arm64State::new();
        cpu.sp = MAIN_SP;
        cpu.pc = loaded.entry_point;
        cpu.tpidrro_el0 = TLS_BASE_ADDR;
        cpu.x[0] = 0;
        cpu.x[1] = kernel.main_thread_handle as u64;

        let code_hash = fnv1a_64(&rom_bytes);
        let mut jit = match config.cpu_mode {
            CpuMode::Jit | CpuMode::Nce => Some(Arm64Jit::new()?),
            CpuMode::Interpreter => None,
        };

        if let Some(j) = &mut jit {
            let pptc = if let Some(dir) = &config.pptc_dir {
                PptcCache::load_from_disk(dir, loaded.title_id, code_hash)
                    .unwrap_or_else(|_| PptcCache::new(loaded.title_id, code_hash, Some(dir)))
            } else {
                PptcCache::new(loaded.title_id, code_hash, None)
            };
            j.pptc = Some(pptc);
            let mut bus = KernelBus64::new(&mut kernel.mem);
            j.warmup_from_pptc(&mut bus);
        }

        Ok(NxCore {
            rom_bytes,
            config,
            cpu,
            jit,
            kernel,
            input: InputState::default(),
            audio_sink: Box::new(NullAudioSink::new(48_000)),
            metadata: loaded.metadata,
            entry_point: loaded.entry_point,
            code_base: loaded.code_base,
            code_size: loaded.code_size,
        })
    }

    pub fn set_audio_sink(&mut self, sink: Box<dyn AudioSink>) {
        self.audio_sink = sink;
    }

    pub fn entry_point(&self) -> u64 {
        self.entry_point
    }

    pub fn code_range(&self) -> (u64, u64) {
        (self.code_base, self.code_size)
    }

    pub fn save_pptc(&self) -> Result<(), String> {
        if let Some(jit) = &self.jit {
            if let Some(pptc) = &jit.pptc {
                return pptc.save_to_disk();
            }
        }
        Ok(())
    }

    pub fn read_memory(&self, addr: u64, len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; len];
        let _ = self.kernel.mem.read(addr, &mut buf);
        buf
    }

    pub fn write_memory(&mut self, addr: u64, data: &[u8]) -> Result<(), String> {
        self.kernel
            .mem
            .write(addr, data)
            .map_err(|e| format!("write failed at 0x{addr:x}: {e:?}"))?;
        if let Some(jit) = &mut self.jit {
            jit.invalidate_range(addr, data.len());
        }
        Ok(())
    }
}

impl ConsoleCore for NxCore {
    fn console_kind(&self) -> ConsoleKind {
        ConsoleKind::Nx
    }

    fn screen_layout(&self) -> ScreenLayout {
        ScreenLayout::for_console(ConsoleKind::Nx)
    }

    fn set_input(&mut self, input: &InputState) {
        self.input = *input;
        self.kernel
            .hid
            .update_shared_memory(&self.input, &mut self.kernel.mem);
    }

    fn run_frame(&mut self, fb: &mut FrameBuffer) -> CoreResult<FrameOutcome> {
        self.kernel
            .hid
            .update_shared_memory(&self.input, &mut self.kernel.mem);

        let mut remaining = self.config.cycles_per_frame;
        while remaining > 0 && !self.cpu.halted && !self.kernel.process_exited {
            let (outcome, executed) = match &mut self.jit {
                Some(jit) => {
                    let mut bus = KernelBus64::new(&mut self.kernel.mem);
                    let res = jit.run_cycles(&mut self.cpu, &mut bus, remaining);
                    let dirty = std::mem::take(&mut bus.dirty_addrs);
                    for (addr, len) in dirty {
                        jit.invalidate_range(addr, len);
                    }
                    res
                }
                None => {
                    let mut bus = KernelBus64::new(&mut self.kernel.mem);
                    interp_run_cycles(&mut self.cpu, &mut bus, remaining)
                }
            };
            remaining = remaining.saturating_sub(executed.max(1));

            match outcome {
                StepOutcome::Continue => {}
                StepOutcome::Svc(svc_id) => {
                    self.kernel.handle_svc(svc_id, &mut self.cpu);
                }
                StepOutcome::Halted => break,
            }
        }

        // Flush audio
        self.kernel.audout.flush_frame(&mut *self.audio_sink);

        // Present framebuffer (1280x720): prefer guest vi framebuffer if mapped, else Maxwell GPU
        if let Some(pixels) = fb.screen_pixels_mut(0) {
            if !self
                .kernel
                .vi
                .copy_guest_framebuffer(&self.kernel.mem, pixels)
            {
                self.kernel.gpu.present_to(pixels);
            }
        }
        let _ = (SWITCH_WIDTH, SWITCH_HEIGHT);

        if self.kernel.process_exited {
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
        self.input = InputState::default();
        Ok(())
    }

    fn save_state(&mut self) -> CoreResult<Vec<u8>> {
        let cpu_bytes = self.cpu.serialize();

        let mut pages = Vec::new();
        let ranges = [
            (0x0800_0000u64, 0x0900_0000u64),
            (
                crate::hle::kernel::MAIN_SP - crate::hle::kernel::STACK_SIZE as u64,
                crate::hle::kernel::MAIN_SP,
            ),
            (TLS_BASE_ADDR, TLS_BASE_ADDR + (PAGE_SIZE as u64) * 4),
            (
                crate::hle::services::hid::HID_SHARED_MEM_ADDR,
                crate::hle::services::hid::HID_SHARED_MEM_ADDR
                    + crate::hle::services::hid::HID_SHARED_MEM_SIZE as u64,
            ),
            (
                crate::hle::kernel::HEAP_BASE_ADDR,
                crate::hle::kernel::HEAP_BASE_ADDR + self.kernel.heap_size as u64,
            ),
        ];

        for (start, end) in ranges {
            let mut addr = start;
            while addr < end {
                if let Some(info) = self.kernel.mem.query(addr) {
                    let mut page_data = [0u8; PAGE_SIZE];
                    if self.kernel.mem.read(addr, &mut page_data).is_ok() {
                        pages.push((addr, info.perms.bits(), info.kind as u8, page_data));
                    }
                }
                addr += PAGE_SIZE as u64;
            }
        }

        let mut out = Vec::new();
        out.extend_from_slice(SAVESTATE_MAGIC);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(cpu_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&cpu_bytes);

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
        if data.len() < 12 || &data[0..4] != SAVESTATE_MAGIC {
            return Err(CoreError::SavestateFailed("invalid NX savestate magic".into()));
        }
        let mut off = 8usize;
        let cpu_len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        if off + cpu_len > data.len() {
            return Err(CoreError::SavestateFailed("truncated CPU state".into()));
        }
        self.cpu
            .deserialize(&data[off..off + cpu_len])
            .map_err(CoreError::SavestateFailed)?;
        off += cpu_len;

        if off + 4 > data.len() {
            return Err(CoreError::SavestateFailed("truncated page count".into()));
        }
        let page_count = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        off += 4;

        for _ in 0..page_count {
            if off + 10 + PAGE_SIZE > data.len() {
                return Err(CoreError::SavestateFailed("truncated page data".into()));
            }
            let p_addr = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
            let perms = PagePerms::from_bits_truncate(data[off + 8]);
            let kind = match data[off + 9] {
                0 => MemoryRegionKind::Code,
                1 => MemoryRegionKind::Stack,
                2 => MemoryRegionKind::Heap,
                3 => MemoryRegionKind::Linear,
                4 => MemoryRegionKind::IpcTls,
                5 => MemoryRegionKind::Shared,
                _ => MemoryRegionKind::Io,
            };
            off += 10;
            let page_data = &data[off..off + PAGE_SIZE];
            off += PAGE_SIZE;

            if self.kernel.mem.query(p_addr).is_none() {
                let _ = self.kernel.mem.map(p_addr, PAGE_SIZE, perms, kind);
            }
            let _ = self.kernel.mem.write_kernel(p_addr, page_data);
        }
        self.kernel.process_exited = false;
        if let Some(jit) = &mut self.jit {
            jit.flush_all();
        }
        Ok(())
    }

    fn rom_metadata(&self) -> Option<&RomMetadata> {
        self.metadata.as_ref()
    }

    fn read_memory(&self, addr: u64, len: usize) -> CoreResult<Vec<u8>> {
        Ok(NxCore::read_memory(self, addr, len))
    }

    fn write_memory(&mut self, addr: u64, data: &[u8]) -> CoreResult<()> {
        NxCore::write_memory(self, addr, data).map_err(CoreError::InvalidState)
    }
}
