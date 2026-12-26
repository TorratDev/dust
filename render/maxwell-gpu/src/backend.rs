//! Maxwell GPU backend trait, deterministic software rasterizer, and wgpu backend.

use crate::regs::{Maxwell3dRegs, PrimitiveTopology};
#[cfg(feature = "wgpu")]
use crate::regs::ShaderStage;
#[cfg(feature = "wgpu")]
use crate::shader::{ir_to_wgsl, ShaderIr};
#[cfg(feature = "wgpu")]
use ahash::{AHashMap, AHasher};
#[cfg(feature = "wgpu")]
use std::hash::{Hash, Hasher};
#[cfg(feature = "wgpu")]
use wgpu::util::DeviceExt;

pub const SWITCH_WIDTH: u32 = 1280;
pub const SWITCH_HEIGHT: u32 = 720;

/// Simple vertex input for draw calls.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 4],
    pub color: [f32; 4],
}

#[cfg(feature = "wgpu")]
fn vertices_to_bytes(vertices: &[Vertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(vertices));
    for v in vertices {
        for f in v.pos.iter().chain(v.color.iter()) {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    bytes
}

#[cfg(feature = "wgpu")]
fn indices_to_bytes(indices: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(indices.len() * 4);
    for &idx in indices {
        bytes.extend_from_slice(&idx.to_le_bytes());
    }
    bytes
}

#[cfg(feature = "wgpu")]
fn hash_str(s: &str) -> u64 {
    let mut h = AHasher::default();
    s.hash(&mut h);
    h.finish()
}

/// Backend abstraction so `render/maxwell-gpu` can run on software, `wgpu`, or optional Vulkan (`ash`).
pub trait MaxwellBackend: Send {
    fn name(&self) -> &'static str;
    fn clear(&mut self, color: [f32; 4], depth: f32, clear_color: bool, clear_depth: bool);
    fn draw_arrays(&mut self, regs: &Maxwell3dRegs, vertices: &[Vertex], topology: PrimitiveTopology);
    fn draw_indexed(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        indices: &[u32],
        topology: PrimitiveTopology,
    );
    fn present_rgba(&self, out: &mut [u32]);
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn set_shaders(&mut self, _vs_wgsl: &str, _fs_wgsl: &str) {}
}

/// Deterministic software rasterizer for headless/CI runs and fallback.
pub struct SoftwareMaxwellBackend {
    width: u32,
    height: u32,
    color_buf: Vec<u32>,
    depth_buf: Vec<f32>,
}

impl SoftwareMaxwellBackend {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize) * (height as usize);
        SoftwareMaxwellBackend {
            width,
            height,
            color_buf: vec![0xFF00_0000; len],
            depth_buf: vec![1.0; len],
        }
    }

    pub fn write_pixel_rgba(&mut self, x: u32, y: u32, rgba: u32) {
        if x < self.width && y < self.height {
            self.color_buf[(y * self.width + x) as usize] = rgba;
        }
    }

    pub fn color_buffer(&self) -> &[u32] {
        &self.color_buf
    }

    fn rasterize_triangle(&mut self, regs: &Maxwell3dRegs, v0: Vertex, v1: Vertex, v2: Vertex) {
        let vp = &regs.viewport;
        let to_screen = |v: Vertex| -> (f32, f32, f32, [f32; 4]) {
            let inv_w = if v.pos[3].abs() > 1e-6 {
                1.0 / v.pos[3]
            } else {
                1.0
            };
            let ndc_x = v.pos[0] * inv_w;
            let ndc_y = v.pos[1] * inv_w;
            let ndc_z = v.pos[2] * inv_w;
            let sx = vp.x + (ndc_x + 1.0) * 0.5 * vp.width;
            let sy = vp.y + (1.0 - ndc_y) * 0.5 * vp.height;
            let sz = vp.depth_near + (ndc_z + 1.0) * 0.5 * (vp.depth_far - vp.depth_near);
            (sx, sy, sz, v.color)
        };

        let (x0, y0, z0, c0) = to_screen(v0);
        let (x1, y1, z1, c1) = to_screen(v1);
        let (x2, y2, z2, c2) = to_screen(v2);

        let area = edge_fn(x0, y0, x1, y1, x2, y2);
        if area.abs() < 1e-6 {
            return;
        }
        let inv_area = 1.0 / area;

        let min_x = x0.min(x1).min(x2).floor().max(0.0) as i32;
        let max_x = x0.max(x1).max(x2).ceil().min((self.width - 1) as f32) as i32;
        let min_y = y0.min(y1).min(y2).floor().max(0.0) as i32;
        let max_y = y0.max(y1).max(y2).ceil().min((self.height - 1) as f32) as i32;

        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let cx = px as f32 + 0.5;
                let cy = py as f32 + 0.5;
                let w0 = edge_fn(x1, y1, x2, y2, cx, cy) * inv_area;
                let w1 = edge_fn(x2, y2, x0, y0, cx, cy) * inv_area;
                let w2 = edge_fn(x0, y0, x1, y1, cx, cy) * inv_area;

                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let idx = (py as u32 * self.width + px as u32) as usize;
                    let z = w0 * z0 + w1 * z1 + w2 * z2;
                    if regs.depth_test_enable && z > self.depth_buf[idx] {
                        continue;
                    }
                    self.depth_buf[idx] = z;

                    let r = (w0 * c0[0] + w1 * c1[0] + w2 * c2[0]).clamp(0.0, 1.0);
                    let g = (w0 * c0[1] + w1 * c1[1] + w2 * c2[1]).clamp(0.0, 1.0);
                    let b = (w0 * c0[2] + w1 * c1[2] + w2 * c2[2]).clamp(0.0, 1.0);
                    let a = (w0 * c0[3] + w1 * c1[3] + w2 * c2[3]).clamp(0.0, 1.0);

                    let out_rgba = if regs.blend_enable && a < 1.0 {
                        let dst = self.color_buf[idx].to_le_bytes();
                        let inv_a = 1.0 - a;
                        let rr = (r * a + (dst[0] as f32 / 255.0) * inv_a) * 255.0;
                        let gg = (g * a + (dst[1] as f32 / 255.0) * inv_a) * 255.0;
                        let bb = (b * a + (dst[2] as f32 / 255.0) * inv_a) * 255.0;
                        u32::from_le_bytes([rr as u8, gg as u8, bb as u8, 255])
                    } else {
                        u32::from_le_bytes([
                            (r * 255.0) as u8,
                            (g * 255.0) as u8,
                            (b * 255.0) as u8,
                            (a * 255.0) as u8,
                        ])
                    };
                    self.color_buf[idx] = out_rgba;
                }
            }
        }
    }
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (cx - ax) * (by - ay) - (cy - ay) * (bx - ax)
}

impl MaxwellBackend for SoftwareMaxwellBackend {
    fn name(&self) -> &'static str {
        "software"
    }

    fn clear(&mut self, color: [f32; 4], depth: f32, clear_color: bool, clear_depth: bool) {
        if clear_color {
            let rgba = u32::from_le_bytes([
                (color[0].clamp(0.0, 1.0) * 255.0) as u8,
                (color[1].clamp(0.0, 1.0) * 255.0) as u8,
                (color[2].clamp(0.0, 1.0) * 255.0) as u8,
                (color[3].clamp(0.0, 1.0) * 255.0) as u8,
            ]);
            self.color_buf.fill(rgba);
        }
        if clear_depth {
            self.depth_buf.fill(depth);
        }
    }

    fn draw_arrays(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        topology: PrimitiveTopology,
    ) {
        match topology {
            PrimitiveTopology::Triangles => {
                for tri in vertices.chunks_exact(3) {
                    self.rasterize_triangle(regs, tri[0], tri[1], tri[2]);
                }
            }
            PrimitiveTopology::TriangleStrip => {
                for i in 0..vertices.len().saturating_sub(2) {
                    if i % 2 == 0 {
                        self.rasterize_triangle(regs, vertices[i], vertices[i + 1], vertices[i + 2]);
                    } else {
                        self.rasterize_triangle(regs, vertices[i + 1], vertices[i], vertices[i + 2]);
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_indexed(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        indices: &[u32],
        topology: PrimitiveTopology,
    ) {
        let mut expanded = Vec::with_capacity(indices.len());
        for &idx in indices {
            if let Some(&v) = vertices.get(idx as usize) {
                expanded.push(v);
            }
        }
        self.draw_arrays(regs, &expanded, topology);
    }

    fn present_rgba(&self, out: &mut [u32]) {
        let n = out.len().min(self.color_buf.len());
        out[..n].copy_from_slice(&self.color_buf[..n]);
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }
}

#[cfg(feature = "wgpu")]
struct WgpuState {
    device: wgpu::Device,
    queue: wgpu::Queue,
    width: u32,
    height: u32,
    color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    readback_buffer: wgpu::Buffer,
    padded_bytes_per_row: u32,
    vs_wgsl: String,
    fs_wgsl: String,
    vs_hash: u64,
    fs_hash: u64,
    pipelines: AHashMap<(u64, u64, u8, bool, bool), wgpu::RenderPipeline>,
}

#[cfg(feature = "wgpu")]
impl WgpuState {
    fn new(device: wgpu::Device, queue: wgpu::Queue, width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let color_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("maxwell-color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("maxwell-depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded.div_ceil(align) * align;
        let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("maxwell-readback"),
            size: (padded_bytes_per_row as u64) * (h as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let vs_wgsl = ir_to_wgsl(&ShaderIr {
            stage: ShaderStage::Vertex,
            ops: Vec::new(),
        });
        let fs_wgsl = ir_to_wgsl(&ShaderIr {
            stage: ShaderStage::Fragment,
            ops: Vec::new(),
        });
        let vs_hash = hash_str(&vs_wgsl);
        let fs_hash = hash_str(&fs_wgsl);

        let mut state = WgpuState {
            device,
            queue,
            width: w,
            height: h,
            color_texture,
            color_view,
            depth_view,
            readback_buffer,
            padded_bytes_per_row,
            vs_wgsl,
            fs_wgsl,
            vs_hash,
            fs_hash,
            pipelines: AHashMap::new(),
        };
        state.clear([0.0, 0.0, 0.0, 1.0], 1.0, true, true);
        state
    }

    fn set_shaders(&mut self, vs_wgsl: &str, fs_wgsl: &str) {
        if !vs_wgsl.is_empty() {
            self.vs_wgsl = vs_wgsl.to_owned();
            self.vs_hash = hash_str(&self.vs_wgsl);
        }
        if !fs_wgsl.is_empty() {
            self.fs_wgsl = fs_wgsl.to_owned();
            self.fs_hash = hash_str(&self.fs_wgsl);
        }
    }

    fn ensure_pipeline(
        &mut self,
        topology: PrimitiveTopology,
        depth_test: bool,
        blend: bool,
    ) -> &(u64, u64, u8, bool, bool) {
        let topo_key = match topology {
            PrimitiveTopology::Points => 0,
            PrimitiveTopology::Lines => 1,
            PrimitiveTopology::Triangles => 2,
            PrimitiveTopology::TriangleStrip => 3,
        };
        let key = (self.vs_hash, self.fs_hash, topo_key, depth_test, blend);
        if !self.pipelines.contains_key(&key) {
            let vs_module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("maxwell-vs"),
                    source: wgpu::ShaderSource::Wgsl(self.vs_wgsl.as_str().into()),
                });
            let fs_module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("maxwell-fs"),
                    source: wgpu::ShaderSource::Wgsl(self.fs_wgsl.as_str().into()),
                });

            let layout = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("maxwell-layout"),
                    bind_group_layouts: &[],
                    push_constant_ranges: &[],
                });

            let vertex_layout = wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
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
                ],
            };

            let wgpu_topology = match topology {
                PrimitiveTopology::Points => wgpu::PrimitiveTopology::PointList,
                PrimitiveTopology::Lines => wgpu::PrimitiveTopology::LineList,
                PrimitiveTopology::Triangles => wgpu::PrimitiveTopology::TriangleList,
                PrimitiveTopology::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
            };

            let pipeline = self
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("maxwell-pipeline"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &vs_module,
                        entry_point: Some("vs_main"),
                        buffers: &[vertex_layout],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &fs_module,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            blend: if blend {
                                Some(wgpu::BlendState::ALPHA_BLENDING)
                            } else {
                                Some(wgpu::BlendState::REPLACE)
                            },
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu_topology,
                        strip_index_format: None,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        polygon_mode: wgpu::PolygonMode::Fill,
                        unclipped_depth: false,
                        conservative: false,
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: depth_test,
                        depth_compare: if depth_test {
                            wgpu::CompareFunction::LessEqual
                        } else {
                            wgpu::CompareFunction::Always
                        },
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    multiview: None,
                    cache: None,
                });
            self.pipelines.insert(key, pipeline);
        }
        // Return a reference to the key in the map so the caller can index `self.pipelines`.
        self.pipelines.get_key_value(&key).unwrap().0
    }

    fn clear(&mut self, color: [f32; 4], depth: f32, clear_color: bool, clear_depth: bool) {
        if !clear_color && !clear_depth {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("maxwell-clear"),
            });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("maxwell-clear-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if clear_color {
                            wgpu::LoadOp::Clear(wgpu::Color {
                                r: color[0].clamp(0.0, 1.0) as f64,
                                g: color[1].clamp(0.0, 1.0) as f64,
                                b: color[2].clamp(0.0, 1.0) as f64,
                                a: color[3].clamp(0.0, 1.0) as f64,
                            })
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if clear_depth {
                            wgpu::LoadOp::Clear(depth.clamp(0.0, 1.0))
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        }
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    fn draw(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        indices: Option<&[u32]>,
        topology: PrimitiveTopology,
    ) {
        if vertices.is_empty() {
            return;
        }
        if let Some(idx) = indices {
            if idx.is_empty() {
                return;
            }
        }
        let key = *self.ensure_pipeline(topology, regs.depth_test_enable, regs.blend_enable);
        let pipeline = &self.pipelines[&key];

        let vb_bytes = vertices_to_bytes(vertices);
        let vb = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("maxwell-vb"),
                contents: &vb_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });

        let ib = indices.map(|idx| {
            let ib_bytes = indices_to_bytes(idx);
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("maxwell-ib"),
                    contents: &ib_bytes,
                    usage: wgpu::BufferUsages::INDEX,
                })
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("maxwell-draw"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("maxwell-draw-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);

            let vp_x = regs.viewport.x.max(0.0).min(self.width as f32);
            let vp_y = regs.viewport.y.max(0.0).min(self.height as f32);
            let vp_w = regs.viewport.width.max(1.0).min(self.width as f32 - vp_x);
            let vp_h = regs.viewport.height.max(1.0).min(self.height as f32 - vp_y);
            let min_d = regs.viewport.depth_near.clamp(0.0, 1.0);
            let max_d = regs.viewport.depth_far.clamp(min_d, 1.0);
            pass.set_viewport(vp_x, vp_y, vp_w, vp_h, min_d, max_d);

            pass.set_vertex_buffer(0, vb.slice(..));
            if let (Some(ib), Some(idx)) = (&ib, indices) {
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..idx.len() as u32, 0, 0..1);
            } else {
                pass.draw(0..vertices.len() as u32, 0..1);
            }
        }
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    fn present_rgba(&self, out: &mut [u32]) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("maxwell-readback-enc"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &self.color_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &self.readback_buffer,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(encoder.finish()));

        let slice = self.readback_buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        if rx.recv().ok().and_then(|r| r.ok()).is_some() {
            let mapped = slice.get_mapped_range();
            let stride = self.padded_bytes_per_row as usize;
            let w = self.width as usize;
            let h = self.height as usize;
            for y in 0..h {
                let row_start = y * stride;
                let dst_start = y * w;
                if dst_start >= out.len() {
                    break;
                }
                let copy_cols = w.min(out.len() - dst_start);
                for x in 0..copy_cols {
                    let off = row_start + x * 4;
                    out[dst_start + x] = u32::from_le_bytes([
                        mapped[off],
                        mapped[off + 1],
                        mapped[off + 2],
                        mapped[off + 3],
                    ]);
                }
            }
            drop(mapped);
            self.readback_buffer.unmap();
        }
    }
}

/// `wgpu` 23.0 Maxwell backend with automatic software fallback when no GPU adapter is present.
#[cfg(feature = "wgpu")]
pub struct WgpuMaxwellBackend {
    wgpu: Option<WgpuState>,
    fallback: SoftwareMaxwellBackend,
}

#[cfg(feature = "wgpu")]
impl WgpuMaxwellBackend {
    pub fn new(width: u32, height: u32) -> Self {
        let instance = wgpu::Instance::default();
        let wgpu = pollster::block_on(async {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions::default())
                .await?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor::default(), None)
                .await
                .ok()?;
            Some(WgpuState::new(device, queue, width, height))
        });
        WgpuMaxwellBackend {
            wgpu,
            fallback: SoftwareMaxwellBackend::new(width, height),
        }
    }

    pub fn has_wgpu_device(&self) -> bool {
        self.wgpu.is_some()
    }

    /// Validates and compiles a translated WGSL shader module on the `wgpu` device if available.
    pub fn compile_wgsl(&self, wgsl: &str) -> bool {
        if let Some(state) = &self.wgpu {
            let _module = state.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("maxwell-sass"),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            true
        } else {
            false
        }
    }
}

#[cfg(feature = "wgpu")]
impl MaxwellBackend for WgpuMaxwellBackend {
    fn name(&self) -> &'static str {
        if self.wgpu.is_some() {
            "wgpu"
        } else {
            "wgpu-software-fallback"
        }
    }

    fn clear(&mut self, color: [f32; 4], depth: f32, clear_color: bool, clear_depth: bool) {
        if let Some(state) = &mut self.wgpu {
            state.clear(color, depth, clear_color, clear_depth);
        } else {
            self.fallback.clear(color, depth, clear_color, clear_depth);
        }
    }

    fn draw_arrays(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        topology: PrimitiveTopology,
    ) {
        if let Some(state) = &mut self.wgpu {
            state.draw(regs, vertices, None, topology);
        } else {
            self.fallback.draw_arrays(regs, vertices, topology);
        }
    }

    fn draw_indexed(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        indices: &[u32],
        topology: PrimitiveTopology,
    ) {
        if let Some(state) = &mut self.wgpu {
            state.draw(regs, vertices, Some(indices), topology);
        } else {
            self.fallback
                .draw_indexed(regs, vertices, indices, topology);
        }
    }

    fn present_rgba(&self, out: &mut [u32]) {
        if let Some(state) = &self.wgpu {
            state.present_rgba(out);
        } else {
            self.fallback.present_rgba(out);
        }
    }

    fn width(&self) -> u32 {
        self.fallback.width()
    }

    fn height(&self) -> u32 {
        self.fallback.height()
    }

    fn set_shaders(&mut self, vs_wgsl: &str, fs_wgsl: &str) {
        if let Some(state) = &mut self.wgpu {
            state.set_shaders(vs_wgsl, fs_wgsl);
        }
    }
}
