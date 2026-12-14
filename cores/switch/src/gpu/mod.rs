//! Switch GPU bridge (`nvhost-as-gpu`, `nvmap`, GPFIFO submission -> `maxwell_gpu::MaxwellProcessor`).

use horizon_hle::VirtualMemory;
use maxwell_gpu::{GpfifoEntry, MaxwellProcessor, SWITCH_HEIGHT, SWITCH_WIDTH};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct NvMapObject {
    pub handle: u32,
    pub id: u32,
    pub size: u32,
    pub cpu_addr: u64,
}

#[derive(Clone, Debug)]
pub struct GpuMapping {
    pub gpu_va: u64,
    pub cpu_va: u64,
    pub size: u64,
}

pub struct SwitchGpu {
    pub processor: MaxwellProcessor,
    pub nvmap_objects: HashMap<u32, NvMapObject>,
    pub next_nvmap_handle: u32,
    pub gpu_mappings: Vec<GpuMapping>,
    pub next_gpu_va: u64,
    pub framebuffer_rgba: Vec<u32>,
}

impl Default for SwitchGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl SwitchGpu {
    pub fn new() -> Self {
        SwitchGpu {
            processor: MaxwellProcessor::new_software(),
            nvmap_objects: HashMap::new(),
            next_nvmap_handle: 1,
            gpu_mappings: Vec::new(),
            next_gpu_va: 0x1_0000_0000,
            framebuffer_rgba: vec![0xFF00_0000; (SWITCH_WIDTH * SWITCH_HEIGHT) as usize],
        }
    }

    pub fn nvmap_create(&mut self, size: u32) -> u32 {
        let handle = self.next_nvmap_handle;
        self.next_nvmap_handle += 1;
        self.nvmap_objects.insert(
            handle,
            NvMapObject {
                handle,
                id: handle,
                size,
                cpu_addr: 0,
            },
        );
        handle
    }

    pub fn nvmap_alloc(&mut self, handle: u32, cpu_addr: u64) -> bool {
        if let Some(obj) = self.nvmap_objects.get_mut(&handle) {
            obj.cpu_addr = cpu_addr;
            true
        } else {
            false
        }
    }

    pub fn map_gpu_space(&mut self, nvmap_handle: u32, gpu_va: Option<u64>, size: u64) -> u64 {
        let cpu_va = self
            .nvmap_objects
            .get(&nvmap_handle)
            .map(|o| o.cpu_addr)
            .unwrap_or(0);
        let va = gpu_va.unwrap_or_else(|| {
            let v = self.next_gpu_va;
            self.next_gpu_va += (size + 0xFFFF) & !0xFFFF;
            v
        });
        self.gpu_mappings.push(GpuMapping {
            gpu_va: va,
            cpu_va,
            size,
        });
        va
    }

    pub fn translate_gpu_va(&self, gpu_va: u64) -> Option<u64> {
        for m in &self.gpu_mappings {
            if gpu_va >= m.gpu_va && gpu_va < m.gpu_va + m.size {
                return Some(m.cpu_va + (gpu_va - m.gpu_va));
            }
        }
        // Fallback: allow direct CPU VA in synthetic/homebrew tests
        Some(gpu_va)
    }

    /// Processes a list of 64-bit GPFIFO entries, reading pushbuffer words from guest `VirtualMemory`.
    pub fn submit_gpfifo(&mut self, entries: &[u64], mem: &VirtualMemory) {
        for &raw in entries {
            let entry = GpfifoEntry::decode(raw);
            let Some(cpu_va) = self.translate_gpu_va(entry.gpu_va) else {
                continue;
            };
            let mut words = Vec::with_capacity(entry.length_words as usize);
            for i in 0..entry.length_words {
                let w = mem.read_u32(cpu_va + (i as u64) * 4).unwrap_or(0);
                words.push(w);
            }
            let mappings = &self.gpu_mappings;
            self.processor.process_pushbuffer(&words, |gpu_addr, buf| {
                let c_va = mappings
                    .iter()
                    .find(|m| gpu_addr >= m.gpu_va && gpu_addr < m.gpu_va + m.size)
                    .map(|m| m.cpu_va + (gpu_addr - m.gpu_va))
                    .unwrap_or(gpu_addr);
                mem.read(c_va, buf).is_ok()
            });
        }
        self.processor
            .backend
            .present_rgba(&mut self.framebuffer_rgba);
    }

    pub fn present_to(&mut self, dst: &mut [u32]) {
        self.processor.backend.present_rgba(&mut self.framebuffer_rgba);
        let n = dst.len().min(self.framebuffer_rgba.len());
        dst[..n].copy_from_slice(&self.framebuffer_rgba[..n]);
    }
}
