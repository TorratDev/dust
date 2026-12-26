//! PICA200 renderer with cached `wgpu` pipelines, software rasterizer fallback, and DisplayTransfer.

use crate::cmdlist::{process_command_list, DrawCall};
use crate::regs::{
    decode_texture_pixel, ColorFormat, CompareFunc, PicaRegs, PrimitiveMode,
};
use crate::shader::ShaderUnit;
use crate::tev::evaluate_tev_soft;
#[cfg(feature = "wgpu")]
use crate::tev::{generate_tev_fragment_wgsl, TevPipelineKey};
#[cfg(feature = "wgpu")]
use ahash::{AHashMap, AHasher};
#[cfg(feature = "wgpu")]
use std::hash::{Hash, Hasher};
#[cfg(feature = "wgpu")]
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayTransferParams {
    pub src_width: u32,
    pub src_height: u32,
    pub dst_width: u32,
    pub dst_height: u32,
    pub src_format: ColorFormat,
    pub dst_format: ColorFormat,
    pub flip_vertical: bool,
    pub downscale_x: bool,
    pub downscale_y: bool,
}

#[cfg(feature = "wgpu")]
struct WgpuBackend {
    device: Arc<wgpu::Device>,
    _queue: Arc<wgpu::Queue>,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: AHashMap<TevPipelineKey, wgpu::RenderPipeline>,
}

#[cfg(feature = "wgpu")]
impl WgpuBackend {
    fn new(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Self {
        let vs_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pica200_vs_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pica200_tex_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pica200_pipeline_layout"),
            bind_group_layouts: &[&vs_bgl, &tex_bgl],
            push_constant_ranges: &[],
        });
        WgpuBackend {
            device,
            _queue: queue,
            pipeline_layout,
            pipelines: AHashMap::new(),
        }
    }

    fn ensure_pipeline(&mut self, key: TevPipelineKey, regs: &PicaRegs, shader: &ShaderUnit) {
        if self.pipelines.contains_key(&key) {
            return;
        }
        let vs_src = shader.translate_vs_to_wgsl();
        let fs_src = generate_tev_fragment_wgsl(regs);

        let vs_mod = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pica200_vs"),
            source: wgpu::ShaderSource::Wgsl(vs_src.into()),
        });
        let fs_mod = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pica200_fs"),
            source: wgpu::ShaderSource::Wgsl(fs_src.into()),
        });

        let vertex_buffers = [wgpu::VertexBufferLayout {
            array_stride: 64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 32,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 48,
                    shader_location: 3,
                },
            ],
        }];

        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("pica200_tev_pipeline"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &vs_mod,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &vertex_buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &fs_mod,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: if key.blend.enabled {
                            Some(wgpu::BlendState::ALPHA_BLENDING)
                        } else {
                            Some(wgpu::BlendState::REPLACE)
                        },
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        self.pipelines.insert(key, pipeline);
    }
}

/// PICA200 3D GPU renderer.
pub struct Pica200Renderer {
    pub regs: PicaRegs,
    pub shader: ShaderUnit,
    pub color_target: Vec<u32>,
    pub depth_target: Vec<f32>,
    pub target_width: u32,
    pub target_height: u32,
    #[cfg(feature = "wgpu")]
    wgpu: Option<WgpuBackend>,
}

impl Default for Pica200Renderer {
    fn default() -> Self {
        Self::new_headless()
    }
}

impl Pica200Renderer {
    pub fn new_headless() -> Self {
        Self {
            regs: PicaRegs::new(),
            shader: ShaderUnit::new(),
            color_target: vec![0xFF00_0000; 400 * 240],
            depth_target: vec![1.0; 400 * 240],
            target_width: 400,
            target_height: 240,
            #[cfg(feature = "wgpu")]
            wgpu: None,
        }
    }

    #[cfg(feature = "wgpu")]
    pub fn with_wgpu(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Self {
        let mut r = Self::new_headless();
        r.wgpu = Some(WgpuBackend::new(device, queue));
        r
    }

    pub fn cached_pipeline_count(&self) -> usize {
        #[cfg(feature = "wgpu")]
        {
            self.wgpu.as_ref().map_or(0, |w| w.pipelines.len())
        }
        #[cfg(not(feature = "wgpu"))]
        {
            0
        }
    }

    fn ensure_target_size(&mut self, width: u32, height: u32) {
        let len = (width as usize).saturating_mul(height as usize);
        if self.target_width != width || self.target_height != height {
            self.target_width = width;
            self.target_height = height;
            self.color_target.resize(len, 0xFF00_0000);
            self.depth_target.resize(len, 1.0);
        }
    }

    /// Executes a PICA200 command list, reading vertex/index/texture data via `read_mem`
    /// and flushing the rendered color target to guest memory via `write_mem` on `FINALIZE`.
    pub fn execute_command_list(
        &mut self,
        cmd_words: &[u32],
        read_mem: &mut dyn FnMut(u32, &mut [u8]),
        write_mem: &mut dyn FnMut(u32, &[u8]),
    ) {
        let mut draws = Vec::new();
        let mut finalized = false;

        process_command_list(
            cmd_words,
            &mut self.regs,
            &mut self.shader,
            |dc| draws.push(dc),
            || finalized = true,
        );

        let fb_cfg = self.regs.framebuffer_config();
        self.ensure_target_size(fb_cfg.width.min(1024), fb_cfg.height.min(1024));

        for dc in draws {
            self.execute_draw(dc, read_mem);
        }

        if finalized && fb_cfg.color_addr != 0 {
            self.flush_color_target(fb_cfg.color_addr, fb_cfg.color_format, write_mem);
        }
    }

    fn execute_draw(&mut self, dc: DrawCall, read_mem: &mut dyn FnMut(u32, &mut [u8])) {
        #[cfg(feature = "wgpu")]
        if let Some(wgpu) = &mut self.wgpu {
            let mut hasher = AHasher::default();
            self.shader.program[..64].hash(&mut hasher);
            let vs_hash = hasher.finish();
            let key = TevPipelineKey::from_regs(&self.regs, vs_hash);
            wgpu.ensure_pipeline(key, &self.regs, &self.shader);
        }

        let attr_cfg = self.regs.vertex_attr_config();
        let num_attrs = (attr_cfg.num_attrs as usize).clamp(1, 16);
        let stride = num_attrs * 16; // 4x f32 per attribute
        let mut vertices = Vec::with_capacity(dc.num_vertices as usize);
        let mut stack_buf = [0u8; 256];
        let mut heap_buf = Vec::new();

        for v_idx in 0..dc.num_vertices {
            let idx = if dc.indexed {
                let idx_base = (self.regs.read(0x0227) & 0x0FFF_FFFF) + self.regs.vertex_attr_config().base_addr;
                let mut b = [0u8; 2];
                read_mem(idx_base + (dc.first_vertex + v_idx) * 2, &mut b);
                u16::from_le_bytes(b) as u32
            } else {
                dc.first_vertex + v_idx
            };

            let mut inputs = [[0.0f32; 4]; 16];
            let v_addr = attr_cfg.base_addr.wrapping_add(idx * stride as u32);
            let buf: &mut [u8] = if stride <= stack_buf.len() {
                stack_buf[..stride].fill(0);
                &mut stack_buf[..stride]
            } else {
                heap_buf.clear();
                heap_buf.resize(stride, 0);
                &mut heap_buf[..stride]
            };
            read_mem(v_addr, buf);
            for (a, slot) in inputs.iter_mut().enumerate().take(num_attrs) {
                let off = a * 16;
                *slot = [
                    f32::from_le_bytes(buf[off..off + 4].try_into().unwrap()),
                    f32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap()),
                    f32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap()),
                    f32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap()),
                ];
            }
            let out = self.shader.run_vertex_shader(&inputs);
            vertices.push(out);
        }

        // Load enabled textures
        let mut tex_data = [Vec::new(), Vec::new(), Vec::new()];
        let tex_units = [
            self.regs.texture_unit(0),
            self.regs.texture_unit(1),
            self.regs.texture_unit(2),
        ];
        for (i, unit) in tex_units.iter().enumerate() {
            if unit.enabled && unit.width > 0 && unit.height > 0 && unit.addr != 0 {
                let byte_size = (unit.width as usize) * (unit.height as usize) * 4;
                tex_data[i].resize(byte_size, 0);
                read_mem(unit.addr, &mut tex_data[i]);
            }
        }

        let vp = self.regs.viewport();
        let w = self.target_width;
        let h = self.target_height;
        let depth_cfg = self.regs.depth_stencil_config();
        let blend_cfg = self.regs.blend_config();

        let tris: Vec<[usize; 3]> = match dc.primitive {
            PrimitiveMode::Triangles | PrimitiveMode::GeometryPrimitive => {
                (0..vertices.len() / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect()
            }
            PrimitiveMode::TriangleStrip => {
                if vertices.len() < 3 {
                    Vec::new()
                } else {
                    (0..vertices.len() - 2)
                        .map(|i| if i % 2 == 0 { [i, i + 1, i + 2] } else { [i + 1, i, i + 2] })
                        .collect()
                }
            }
            PrimitiveMode::TriangleFan => {
                if vertices.len() < 3 {
                    Vec::new()
                } else {
                    (1..vertices.len() - 1).map(|i| [0, i, i + 1]).collect()
                }
            }
        };

        for tri in tris {
            let v0 = &vertices[tri[0]];
            let v1 = &vertices[tri[1]];
            let v2 = &vertices[tri[2]];

            let to_screen = |pos: [f32; 4]| -> [f32; 3] {
                let inv_w = if pos[3].abs() > 1e-6 { 1.0 / pos[3] } else { 1.0 };
                let ndc_x = pos[0] * inv_w;
                let ndc_y = pos[1] * inv_w;
                let ndc_z = pos[2] * inv_w;
                let sx = vp.x + (ndc_x + 1.0) * vp.half_width;
                let sy = vp.y + (1.0 - ndc_y) * vp.half_height;
                let sz = (ndc_z * vp.depth_scale + vp.depth_offset).clamp(0.0, 1.0);
                [sx, sy, sz]
            };

            let p0 = to_screen(v0[0]);
            let p1 = to_screen(v1[0]);
            let p2 = to_screen(v2[0]);

            let min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as i32;
            let max_x = (p0[0].max(p1[0]).max(p2[0]).ceil() as i32).min((w as i32) - 1);
            let min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as i32;
            let max_y = (p0[1].max(p1[1]).max(p2[1]).ceil() as i32).min((h as i32) - 1);

            let area = edge_fn(p0, p1, p2[0], p2[1]);
            if area.abs() < 1e-6 {
                continue;
            }

            for py in min_y..=max_y {
                for px in min_x..=max_x {
                    let cx = px as f32 + 0.5;
                    let cy = py as f32 + 0.5;
                    let w0 = edge_fn(p1, p2, cx, cy) / area;
                    let w1 = edge_fn(p2, p0, cx, cy) / area;
                    let w2 = edge_fn(p0, p1, cx, cy) / area;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }

                    let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                    let fb_idx = (py as u32 * w + px as u32) as usize;
                    if depth_cfg.depth_test_enabled && !depth_cmp(depth_cfg.depth_func, z, self.depth_target[fb_idx]) {
                        continue;
                    }

                    let primary = [
                        w0 * v0[1][0] + w1 * v1[1][0] + w2 * v2[1][0],
                        w0 * v0[1][1] + w1 * v1[1][1] + w2 * v2[1][1],
                        w0 * v0[1][2] + w1 * v1[1][2] + w2 * v2[1][2],
                        w0 * v0[1][3] + w1 * v1[1][3] + w2 * v2[1][3],
                    ];

                    let mut sampled = [[1.0f32; 4]; 3];
                    for t in 0..3 {
                        if tex_units[t].enabled && !tex_data[t].is_empty() {
                            let uv_attr = 2 + t;
                            let u = w0 * v0[uv_attr][0] + w1 * v1[uv_attr][0] + w2 * v2[uv_attr][0];
                            let v = w0 * v0[uv_attr][1] + w1 * v1[uv_attr][1] + w2 * v2[uv_attr][1];
                            let tx = ((u.fract() + 1.0).fract() * tex_units[t].width as f32) as u32;
                            let ty = ((v.fract() + 1.0).fract() * tex_units[t].height as f32) as u32;
                            sampled[t] = decode_texture_pixel(
                                &tex_data[t],
                                tex_units[t].width,
                                tex_units[t].height,
                                tex_units[t].format,
                                tx,
                                ty,
                            );
                        }
                    }

                    let Some(mut out_col) = evaluate_tev_soft(&self.regs, primary, sampled) else {
                        continue;
                    };

                    if depth_cfg.depth_write_enabled {
                        self.depth_target[fb_idx] = z;
                    }

                    if blend_cfg.enabled {
                        let dst = self.color_target[fb_idx];
                        let dr = (dst & 0xFF) as f32 / 255.0;
                        let dg = ((dst >> 8) & 0xFF) as f32 / 255.0;
                        let db = ((dst >> 16) & 0xFF) as f32 / 255.0;
                        let sa = out_col[3];
                        out_col[0] = out_col[0] * sa + dr * (1.0 - sa);
                        out_col[1] = out_col[1] * sa + dg * (1.0 - sa);
                        out_col[2] = out_col[2] * sa + db * (1.0 - sa);
                    }

                    let r = (out_col[0] * 255.0).round() as u32;
                    let g = (out_col[1] * 255.0).round() as u32;
                    let b = (out_col[2] * 255.0).round() as u32;
                    let a = (out_col[3] * 255.0).round() as u32;
                    self.color_target[fb_idx] = r | (g << 8) | (b << 16) | (a << 24);
                }
            }
        }
    }

    fn flush_color_target(
        &self,
        dst_addr: u32,
        fmt: ColorFormat,
        write_mem: &mut dyn FnMut(u32, &[u8]),
    ) {
        let bpp = fmt.bytes_per_pixel();
        let mut out = vec![0u8; self.color_target.len() * bpp];
        for (i, &px) in self.color_target.iter().enumerate() {
            let r = (px & 0xFF) as u8;
            let g = ((px >> 8) & 0xFF) as u8;
            let b = ((px >> 16) & 0xFF) as u8;
            let a = ((px >> 24) & 0xFF) as u8;
            match fmt {
                ColorFormat::Rgba8 => {
                    out[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, a]);
                }
                ColorFormat::Rgb8 => {
                    out[i * 3..i * 3 + 3].copy_from_slice(&[b, g, r]);
                }
                ColorFormat::Rgb565 => {
                    let v = ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3);
                    out[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
                ColorFormat::Rgb5551 => {
                    let v = ((r as u16 >> 3) << 11)
                        | ((g as u16 >> 3) << 6)
                        | ((b as u16 >> 3) << 1)
                        | u16::from(a >= 128);
                    out[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
                ColorFormat::Rgba4 => {
                    let v = ((r as u16 >> 4) << 12)
                        | ((g as u16 >> 4) << 8)
                        | ((b as u16 >> 4) << 4)
                        | (a as u16 >> 4);
                    out[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        write_mem(dst_addr, &out);
    }

    /// Implements `gsp::Gpu` `DisplayTransfer` (format conversion + optional vertical flip/downscale).
    pub fn display_transfer(src: &[u8], dst: &mut [u8], params: DisplayTransferParams) {
        let src_bpp = params.src_format.bytes_per_pixel();
        let dst_bpp = params.dst_format.bytes_per_pixel();
        let x_step = if params.downscale_x { 2 } else { 1 };
        let y_step = if params.downscale_y { 2 } else { 1 };

        for dy in 0..params.dst_height {
            let sy = if params.flip_vertical {
                params.src_height.saturating_sub(1 + dy * y_step)
            } else {
                (dy * y_step).min(params.src_height.saturating_sub(1))
            };
            for dx in 0..params.dst_width {
                let sx = (dx * x_step).min(params.src_width.saturating_sub(1));
                let s_off = (sy * params.src_width + sx) as usize * src_bpp;
                let d_off = (dy * params.dst_width + dx) as usize * dst_bpp;
                let Some(s_px) = src.get(s_off..s_off + src_bpp) else {
                    continue;
                };
                let Some(d_px) = dst.get_mut(d_off..d_off + dst_bpp) else {
                    continue;
                };
                let rgba = decode_linear_pixel(s_px, params.src_format);
                encode_linear_pixel(rgba, params.dst_format, d_px);
            }
        }
    }
}

#[inline]
fn edge_fn(a: [f32; 3], b: [f32; 3], cx: f32, cy: f32) -> f32 {
    (cx - a[0]) * (b[1] - a[1]) - (cy - a[1]) * (b[0] - a[0])
}

#[inline]
fn depth_cmp(func: CompareFunc, z: f32, cur: f32) -> bool {
    match func {
        CompareFunc::Never => false,
        CompareFunc::Always => true,
        CompareFunc::Equal => (z - cur).abs() < 1e-6,
        CompareFunc::NotEqual => (z - cur).abs() >= 1e-6,
        CompareFunc::Less => z < cur,
        CompareFunc::LessOrEqual => z <= cur,
        CompareFunc::Greater => z > cur,
        CompareFunc::GreaterOrEqual => z >= cur,
    }
}

fn decode_linear_pixel(src: &[u8], fmt: ColorFormat) -> [u8; 4] {
    match fmt {
        ColorFormat::Rgba8 => [src[3], src[2], src[1], src[0]],
        ColorFormat::Rgb8 => [src[2], src[1], src[0], 0xFF],
        ColorFormat::Rgb565 => {
            let p = u16::from_le_bytes([src[0], src[1]]);
            [
                (((p >> 11) & 0x1F) * 255 / 31) as u8,
                (((p >> 5) & 0x3F) * 255 / 63) as u8,
                ((p & 0x1F) * 255 / 31) as u8,
                0xFF,
            ]
        }
        ColorFormat::Rgb5551 => {
            let p = u16::from_le_bytes([src[0], src[1]]);
            [
                (((p >> 11) & 0x1F) * 255 / 31) as u8,
                (((p >> 6) & 0x1F) * 255 / 31) as u8,
                (((p >> 1) & 0x1F) * 255 / 31) as u8,
                if (p & 1) != 0 { 0xFF } else { 0 },
            ]
        }
        ColorFormat::Rgba4 => {
            let p = u16::from_le_bytes([src[0], src[1]]);
            [
                (((p >> 12) & 0xF) * 17) as u8,
                (((p >> 8) & 0xF) * 17) as u8,
                (((p >> 4) & 0xF) * 17) as u8,
                ((p & 0xF) * 17) as u8,
            ]
        }
    }
}

fn encode_linear_pixel(rgba: [u8; 4], fmt: ColorFormat, dst: &mut [u8]) {
    let [r, g, b, a] = rgba;
    match fmt {
        ColorFormat::Rgba8 => dst.copy_from_slice(&[a, b, g, r]),
        ColorFormat::Rgb8 => dst.copy_from_slice(&[b, g, r]),
        ColorFormat::Rgb565 => {
            let v = ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3);
            dst.copy_from_slice(&v.to_le_bytes());
        }
        ColorFormat::Rgb5551 => {
            let v = ((r as u16 >> 3) << 11)
                | ((g as u16 >> 3) << 6)
                | ((b as u16 >> 3) << 1)
                | u16::from(a >= 128);
            dst.copy_from_slice(&v.to_le_bytes());
        }
        ColorFormat::Rgba4 => {
            let v = ((r as u16 >> 4) << 12)
                | ((g as u16 >> 4) << 8)
                | ((b as u16 >> 4) << 4)
                | (a as u16 >> 4);
            dst.copy_from_slice(&v.to_le_bytes());
        }
    }
}
