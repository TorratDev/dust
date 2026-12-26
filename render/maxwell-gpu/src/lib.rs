//! Maxwell GPU command processor, SASS->WGSL shader translator, and renderer for Nintendo Switch.

pub mod backend;
pub mod dma;
pub mod gpfifo;
pub mod regs;
pub mod shader;

pub use backend::{
    MaxwellBackend, SoftwareMaxwellBackend, Vertex, SWITCH_HEIGHT, SWITCH_WIDTH,
};
#[cfg(feature = "wgpu")]
pub use backend::WgpuMaxwellBackend;
pub use dma::{block_linear_offset, block_linear_to_linear, linear_to_block_linear};
pub use gpfifo::{
    decode_pushbuffer, CommandHeader, CommandMode, EngineClass, GpfifoEntry, MethodWrite,
};
pub use regs::{GpuTrigger, Maxwell3dRegs, PrimitiveTopology, ShaderStage, SurfaceFormat};
pub use shader::{decode_sass_to_ir, ir_to_wgsl, translate_sass_to_wgsl, IrOp, ShaderIr, ShaderProgram};

use ahash::AHashMap;

/// Top-level Maxwell command processor tying together subchannel bindings, 3D registers,
/// shader cache, and a [`MaxwellBackend`].
pub struct MaxwellProcessor {
    pub regs: Maxwell3dRegs,
    pub subchannels: [Option<EngineClass>; 8],
    pub shader_cache: AHashMap<u64, ShaderProgram>,
    pub backend: Box<dyn MaxwellBackend>,
}

impl Default for MaxwellProcessor {
    fn default() -> Self {
        Self::new_software()
    }
}

impl MaxwellProcessor {
    pub fn new(backend: Box<dyn MaxwellBackend>) -> Self {
        let mut subchannels = [None; 8];
        subchannels[0] = Some(EngineClass::Maxwell3d);
        subchannels[1] = Some(EngineClass::MaxwellCompute);
        subchannels[2] = Some(EngineClass::KeplerI2m);
        subchannels[3] = Some(EngineClass::Fermi2d);
        subchannels[4] = Some(EngineClass::MaxwellDma);
        MaxwellProcessor {
            regs: Maxwell3dRegs::new(),
            subchannels,
            shader_cache: AHashMap::new(),
            backend,
        }
    }

    pub fn new_software() -> Self {
        Self::new(Box::new(SoftwareMaxwellBackend::new(
            SWITCH_WIDTH,
            SWITCH_HEIGHT,
        )))
    }

    /// Translates and caches a SASS shader program for `stage` and binds active VS/FS WGSL
    /// shaders onto the backend when both stages are cached.
    pub fn bind_sass_shader(&mut self, stage: ShaderStage, words: &[u64]) -> Option<u64> {
        let prog = translate_sass_to_wgsl(stage, words).ok()?;
        let hash = prog.hash;
        self.shader_cache.insert(hash, prog);
        self.sync_backend_shaders();
        Some(hash)
    }

    fn sync_backend_shaders(&mut self) {
        let vs = self
            .shader_cache
            .values()
            .find(|p| p.stage == ShaderStage::Vertex)
            .map(|p| p.wgsl.as_str())
            .unwrap_or("");
        let fs = self
            .shader_cache
            .values()
            .find(|p| p.stage == ShaderStage::Fragment)
            .map(|p| p.wgsl.as_str())
            .unwrap_or("");
        if !vs.is_empty() || !fs.is_empty() {
            self.backend.set_shaders(vs, fs);
        }
    }

    /// Processes decoded pushbuffer words using `read_mem` to fetch vertex/index/shader data if needed.
    pub fn process_pushbuffer<F>(&mut self, words: &[u32], mut read_mem: F)
    where
        F: FnMut(u64, &mut [u8]) -> bool,
    {
        for write in decode_pushbuffer(words) {
            // Method 0x0000 binds an engine class to a subchannel.
            if write.method == 0x0000 {
                if let Some(cls) = EngineClass::from_u32(write.value) {
                    if (write.subchannel as usize) < self.subchannels.len() {
                        self.subchannels[write.subchannel as usize] = Some(cls);
                    }
                }
                continue;
            }

            let cls = self
                .subchannels
                .get(write.subchannel as usize)
                .and_then(|c| *c);
            if cls == Some(EngineClass::Maxwell3d) {
                if let Some(trigger) = self.regs.write_method(write.method, write.value) {
                    self.execute_trigger(trigger, &mut read_mem);
                }
            }
        }
    }

    fn execute_trigger<F>(&mut self, trigger: GpuTrigger, read_mem: &mut F)
    where
        F: FnMut(u64, &mut [u8]) -> bool,
    {
        match trigger {
            GpuTrigger::ClearBuffers {
                color_mask,
                depth,
                stencil: _,
            } => {
                self.backend.clear(
                    self.regs.clear_color,
                    self.regs.clear_depth,
                    color_mask != 0,
                    depth,
                );
            }
            GpuTrigger::DrawArrays {
                topology,
                first,
                count,
            } => {
                let verts = self.read_vertices(first, count, read_mem);
                self.backend.draw_arrays(&self.regs, &verts, topology);
            }
            GpuTrigger::DrawIndexed {
                topology,
                first,
                count,
            } => {
                let mut idx_bytes = vec![0u8; (count as usize) * 4];
                if self.regs.index_buffer_addr != 0
                    && read_mem(
                        self.regs.index_buffer_addr + (first as u64) * 4,
                        &mut idx_bytes,
                    )
                {
                    let indices: Vec<u32> = idx_bytes
                        .chunks_exact(4)
                        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
                        .collect();
                    let max_idx = indices.iter().copied().max().unwrap_or(0);
                    let verts = self.read_vertices(0, max_idx + 1, read_mem);
                    self.backend
                        .draw_indexed(&self.regs, &verts, &indices, topology);
                }
            }
        }
    }

    fn read_vertices<F>(&self, first: u32, count: u32, read_mem: &mut F) -> Vec<Vertex>
    where
        F: FnMut(u64, &mut [u8]) -> bool,
    {
        let vb = self.regs.vertex_buffers[0];
        let stride = if vb.stride >= 32 { vb.stride as usize } else { 32 };
        let mut out = Vec::with_capacity(count as usize);
        if vb.address == 0 || count == 0 {
            return out;
        }
        let mut buf = vec![0u8; stride];
        for i in 0..count {
            let addr = vb.address + ((first + i) as u64) * (stride as u64);
            if !read_mem(addr, &mut buf) {
                break;
            }
            let f = |off: usize| -> f32 {
                f32::from_le_bytes(buf[off..off + 4].try_into().unwrap_or([0; 4]))
            };
            out.push(Vertex {
                pos: [f(0), f(4), f(8), f(12)],
                color: [f(16), f(20), f(24), f(28)],
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushbuffer_decodes_all_four_modes() {
        let words = [
            // Mode 1: Increasing, subch 0, method 0x360, count 4
            CommandHeader::encode(CommandMode::Increasing, 0, 0x360, 4),
            1.0f32.to_bits(),
            0.5f32.to_bits(),
            0.25f32.to_bits(),
            1.0f32.to_bits(),
            // Mode 3: NonIncreasing, subch 0, method 0x100, count 2
            CommandHeader::encode(CommandMode::NonIncreasing, 0, 0x100, 2),
            10,
            20,
            // Mode 4: InlineData, subch 0, method 0x674, val 0x3C
            CommandHeader::encode(CommandMode::InlineData, 0, 0x674, 0x3C),
            // Mode 5: OneInc, subch 0, method 0x5F2, count 3
            CommandHeader::encode(CommandMode::OneInc, 0, 0x5F2, 3),
            0,
            3,
            4,
        ];
        let writes = decode_pushbuffer(&words);
        assert_eq!(writes.len(), 10);
        assert_eq!(writes[0].method, 0x360);
        assert_eq!(writes[3].method, 0x363);
        assert_eq!(writes[4].method, 0x100);
        assert_eq!(writes[5].method, 0x100);
        assert_eq!(writes[6].method, 0x674);
        assert_eq!(writes[6].value, 0x3C);
        assert_eq!(writes[7].method, 0x5F2);
        assert_eq!(writes[8].method, 0x5F3);
        assert_eq!(writes[9].method, 0x5F3);
    }

    #[test]
    fn dma_block_linear_round_trip() {
        let w = 128usize;
        let h = 16usize;
        let src: Vec<u8> = (0..(w * h)).map(|i| (i & 0xFF) as u8).collect();
        let bl = linear_to_block_linear(&src, w, h, 2);
        let back = block_linear_to_linear(&bl, w, h, 2);
        assert_eq!(src, back);
    }

    #[test]
    fn sass_to_wgsl_translation() {
        let vs_words = [
            0xEFD8_0000_0000_0001u64, // ALD r1, attr[0]
            0x5C58_0000_0010_0102u64, // FADD r2, r1, r1
            0xEFF0_0000_0000_0002u64, // AST attr[0], r2
            0xE300_0000_0000_0000u64, // EXIT
        ];
        let prog = translate_sass_to_wgsl(ShaderStage::Vertex, &vs_words).unwrap();
        assert!(prog.wgsl.contains("@vertex"));
        assert!(prog.wgsl.contains("fn vs_main"));
        assert!(prog.wgsl.contains("out.pos[0]"));

        let fs_words = [
            0xF0C8_0000_3F80_0001u64, // MOV32I r1, 1.0f
            0xE300_0000_0000_0000u64, // EXIT
        ];
        let fprog = translate_sass_to_wgsl(ShaderStage::Fragment, &fs_words).unwrap();
        assert!(fprog.wgsl.contains("@fragment"));
        assert!(fprog.wgsl.contains("fn fs_main"));
    }

    #[test]
    fn software_rasterizer_clear_and_triangle() {
        let mut proc = MaxwellProcessor::new_software();
        let push = [
            CommandHeader::encode(CommandMode::Increasing, 0, 0x360, 4),
            0.0f32.to_bits(),
            0.0f32.to_bits(),
            1.0f32.to_bits(),
            1.0f32.to_bits(),
            CommandHeader::encode(CommandMode::InlineData, 0, 0x674, 0x3C),
        ];
        proc.process_pushbuffer(&push, |_, _| false);

        let mut fb = vec![0u32; (SWITCH_WIDTH * SWITCH_HEIGHT) as usize];
        proc.backend.present_rgba(&mut fb);
        assert_eq!(fb[0], 0xFFFF_0000); // Blue=255, Alpha=255 in little-endian RGBA

        let verts = [
            Vertex {
                pos: [0.0, 0.5, 0.0, 1.0],
                color: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                pos: [-0.5, -0.5, 0.0, 1.0],
                color: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                pos: [0.5, -0.5, 0.0, 1.0],
                color: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        proc.backend
            .draw_arrays(&proc.regs, &verts, PrimitiveTopology::Triangles);
        proc.backend.present_rgba(&mut fb);
        let center = fb[(360 * SWITCH_WIDTH + 640) as usize];
        assert_eq!(center, 0xFF00_00FF); // Red=255, Alpha=255
    }

    #[cfg(feature = "wgpu")]
    #[test]
    fn wgpu_backend_clear_draw_and_shader_binding() {
        let mut proc = MaxwellProcessor::new(Box::new(WgpuMaxwellBackend::new(64, 64)));
        proc.regs.viewport.width = 64.0;
        proc.regs.viewport.height = 64.0;

        // Clear to blue (RGBA = [0, 0, 1, 1] -> 0xFFFF_0000 in LE u32)
        proc.backend.clear([0.0, 0.0, 1.0, 1.0], 1.0, true, true);
        let mut fb = vec![0u32; 64 * 64];
        proc.backend.present_rgba(&mut fb);
        assert_eq!(fb[0], 0xFFFF_0000);

        // Bind translated SASS shaders (pass-through VS + FS)
        let vs_words = [0xE300_0000_0000_0000u64]; // EXIT
        let fs_words = [0xE300_0000_0000_0000u64]; // EXIT
        assert!(proc.bind_sass_shader(ShaderStage::Vertex, &vs_words).is_some());
        assert!(proc.bind_sass_shader(ShaderStage::Fragment, &fs_words).is_some());

        // Draw a full-screen green quad using draw_indexed
        let verts = [
            Vertex {
                pos: [-1.0, 1.0, 0.0, 1.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
            Vertex {
                pos: [-1.0, -1.0, 0.0, 1.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
            Vertex {
                pos: [1.0, -1.0, 0.0, 1.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
            Vertex {
                pos: [1.0, 1.0, 0.0, 1.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
        ];
        let indices = [0u32, 1, 2, 0, 2, 3];
        proc.backend
            .draw_indexed(&proc.regs, &verts, &indices, PrimitiveTopology::Triangles);
        proc.backend.present_rgba(&mut fb);
        assert_eq!(fb[32 * 64 + 32], 0xFF00_FF00); // Green=255, Alpha=255
    }
}
