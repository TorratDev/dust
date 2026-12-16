//! Maxwell 3D (`0xB197`) register file and draw state.

/// Pixel format for render targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SurfaceFormat {
    #[default]
    Rgba8Unorm,
    Bgra8Unorm,
    Rgb565,
}

impl SurfaceFormat {
    pub fn from_maxwell(val: u32) -> Self {
        match val & 0xFF {
            0xCF | 0xD5 => SurfaceFormat::Bgra8Unorm,
            0xE8 => SurfaceFormat::Rgb565,
            _ => SurfaceFormat::Rgba8Unorm,
        }
    }
}

/// Shader pipeline stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderTargetDesc {
    pub address: u64,
    pub width: u32,
    pub height: u32,
    pub format: SurfaceFormat,
}

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub depth_near: f32,
    pub depth_far: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 720.0,
            depth_near: 0.0,
            depth_far: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VertexBufferDesc {
    pub address: u64,
    pub limit: u64,
    pub stride: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VertexAttribDesc {
    pub buffer_index: u8,
    pub offset: u16,
    pub format: u8,
    pub size: u8,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ShaderProgramConfig {
    pub enabled: bool,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ConstBufferBinding {
    pub address: u64,
    pub size: u32,
}

/// Primitive topology for draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrimitiveTopology {
    Points,
    Lines,
    #[default]
    Triangles,
    TriangleStrip,
}

impl PrimitiveTopology {
    pub fn from_maxwell(val: u32) -> Self {
        match val & 0xFFFF {
            0 => PrimitiveTopology::Points,
            1 => PrimitiveTopology::Lines,
            4 => PrimitiveTopology::Triangles,
            5 => PrimitiveTopology::TriangleStrip,
            _ => PrimitiveTopology::Triangles,
        }
    }
}

/// Draw or clear event emitted when a trigger method is written.
#[derive(Clone, Debug, PartialEq)]
pub enum GpuTrigger {
    ClearBuffers {
        color_mask: u8,
        depth: bool,
        stencil: bool,
    },
    DrawArrays {
        topology: PrimitiveTopology,
        first: u32,
        count: u32,
    },
    DrawIndexed {
        topology: PrimitiveTopology,
        first: u32,
        count: u32,
    },
}

/// Maxwell 3D (`0xB197`) register state.
#[derive(Clone, Debug)]
pub struct Maxwell3dRegs {
    pub render_targets: [RenderTargetDesc; 8],
    pub viewport: Viewport,
    pub clear_color: [f32; 4],
    pub clear_depth: f32,
    pub depth_test_enable: bool,
    pub blend_enable: bool,
    pub shader_base: u64,
    pub vertex_shader: ShaderProgramConfig,
    pub fragment_shader: ShaderProgramConfig,
    pub vertex_buffers: [VertexBufferDesc; 16],
    pub vertex_attribs: [VertexAttribDesc; 16],
    pub const_buffers: [ConstBufferBinding; 18],
    pub index_buffer_addr: u64,
    pub vertex_array_first: u32,
    pub vertex_array_count: u32,
    pub index_array_first: u32,
    pub index_array_count: u32,
    pub topology: PrimitiveTopology,
    pub raw: [u32; 0xE00],
}

impl Default for Maxwell3dRegs {
    fn default() -> Self {
        Self::new()
    }
}

impl Maxwell3dRegs {
    pub fn new() -> Self {
        let mut regs = Maxwell3dRegs {
            render_targets: [RenderTargetDesc::default(); 8],
            viewport: Viewport::default(),
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear_depth: 1.0,
            depth_test_enable: false,
            blend_enable: false,
            shader_base: 0,
            vertex_shader: ShaderProgramConfig::default(),
            fragment_shader: ShaderProgramConfig::default(),
            vertex_buffers: [VertexBufferDesc::default(); 16],
            vertex_attribs: [VertexAttribDesc::default(); 16],
            const_buffers: [ConstBufferBinding::default(); 18],
            index_buffer_addr: 0,
            vertex_array_first: 0,
            vertex_array_count: 0,
            index_array_first: 0,
            index_array_count: 0,
            topology: PrimitiveTopology::Triangles,
            raw: [0; 0xE00],
        };
        regs.render_targets[0].width = 1280;
        regs.render_targets[0].height = 720;
        regs
    }

    /// Writes a Maxwell 3D method (`method` is word offset, i.e., byte offset / 4).
    pub fn write_method(&mut self, method: u16, val: u32) -> Option<GpuTrigger> {
        let m = method as usize;
        if m < self.raw.len() {
            self.raw[m] = val;
        }

        // Render target 0..7 (each RT occupies 16 methods starting at 0x200)
        if (0x200..0x280).contains(&m) {
            let rt = (m - 0x200) / 16;
            let field = (m - 0x200) % 16;
            match field {
                0 => {
                    self.render_targets[rt].address =
                        (self.render_targets[rt].address & 0xFFFF_FFFF) | ((val as u64) << 32);
                }
                1 => {
                    self.render_targets[rt].address =
                        (self.render_targets[rt].address & 0xFFFF_FFFF_0000_0000) | (val as u64);
                }
                2 => self.render_targets[rt].width = val,
                3 => self.render_targets[rt].height = val,
                4 => self.render_targets[rt].format = SurfaceFormat::from_maxwell(val),
                _ => {}
            }
            return None;
        }

        match method {
            // Clear color RGBA (0x360..0x363)
            0x360 => self.clear_color[0] = f32::from_bits(val),
            0x361 => self.clear_color[1] = f32::from_bits(val),
            0x362 => self.clear_color[2] = f32::from_bits(val),
            0x363 => self.clear_color[3] = f32::from_bits(val),
            0x364 => self.clear_depth = f32::from_bits(val),

            // Viewport 0 (0x280..0x285)
            0x280 => self.viewport.width = f32::from_bits(val) * 2.0,
            0x281 => self.viewport.height = f32::from_bits(val).abs() * 2.0,
            0x282 => self.viewport.depth_far = f32::from_bits(val),
            0x283 => self.viewport.x = f32::from_bits(val) - self.viewport.width * 0.5,
            0x284 => self.viewport.y = f32::from_bits(val) - self.viewport.height * 0.5,
            0x285 => self.viewport.depth_near = f32::from_bits(val),

            // Vertex array start/count & draw trigger
            0x35D => self.vertex_array_first = val,
            0x35E => self.vertex_array_count = val,
            0x585 => {
                self.topology = PrimitiveTopology::from_maxwell(val);
                return Some(GpuTrigger::DrawArrays {
                    topology: self.topology,
                    first: self.vertex_array_first,
                    count: self.vertex_array_count,
                });
            }
            0x586 => {} // End
            0x5F2 => self.index_array_first = val,
            0x5F3 => {
                self.index_array_count = val;
                return Some(GpuTrigger::DrawIndexed {
                    topology: self.topology,
                    first: self.index_array_first,
                    count: self.index_array_count,
                });
            }

            // Depth & Blend
            0x4B3 => self.depth_test_enable = (val & 1) != 0,
            0x4D7 => self.blend_enable = (val & 1) != 0,

            // Shader base & stage configs
            0x582 => {
                self.shader_base = (self.shader_base & 0xFFFF_FFFF) | ((val as u64) << 32);
            }
            0x583 => {
                self.shader_base =
                    (self.shader_base & 0xFFFF_FFFF_0000_0000) | (val as u64);
            }
            // Vertex program B (stage 1) & Fragment program (stage 5)
            0x810 => self.vertex_shader.enabled = (val & 1) != 0,
            0x811 => self.vertex_shader.offset = val,
            0x850 => self.fragment_shader.enabled = (val & 1) != 0,
            0x851 => self.fragment_shader.offset = val,

            // Clear buffers trigger (0x674)
            0x674 => {
                let depth = (val & 0x1) != 0;
                let stencil = (val & 0x2) != 0;
                let color_mask = ((val >> 2) & 0xF) as u8;
                return Some(GpuTrigger::ClearBuffers {
                    color_mask,
                    depth,
                    stencil,
                });
            }

            // Index buffer address (0x5F8..0x5F9)
            0x5F8 => {
                self.index_buffer_addr =
                    (self.index_buffer_addr & 0xFFFF_FFFF) | ((val as u64) << 32);
            }
            0x5F9 => {
                self.index_buffer_addr =
                    (self.index_buffer_addr & 0xFFFF_FFFF_0000_0000) | (val as u64);
            }
            _ => {}
        }

        None
    }
}
