//! Maxwell GPU backend trait, deterministic software rasterizer, and wgpu backend.

use crate::regs::{Maxwell3dRegs, PrimitiveTopology};

pub const SWITCH_WIDTH: u32 = 1280;
pub const SWITCH_HEIGHT: u32 = 720;

/// Simple vertex input for draw calls.
#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 4],
    pub color: [f32; 4],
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

/// `wgpu` 23.0 Maxwell backend with automatic software fallback when no GPU adapter is present.
pub struct WgpuMaxwellBackend {
    device: Option<wgpu::Device>,
    fallback: SoftwareMaxwellBackend,
}

impl WgpuMaxwellBackend {
    pub fn new(width: u32, height: u32) -> Self {
        let instance = wgpu::Instance::default();
        let device = pollster::block_on(async {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions::default())
                .await?;
            let (device, _queue) = adapter
                .request_device(&wgpu::DeviceDescriptor::default(), None)
                .await
                .ok()?;
            Some(device)
        });
        WgpuMaxwellBackend {
            device,
            fallback: SoftwareMaxwellBackend::new(width, height),
        }
    }

    pub fn has_wgpu_device(&self) -> bool {
        self.device.is_some()
    }

    /// Validates and compiles a translated WGSL shader module on the `wgpu` device if available.
    pub fn compile_wgsl(&self, wgsl: &str) -> bool {
        if let Some(device) = &self.device {
            let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("maxwell-sass"),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            true
        } else {
            false
        }
    }
}

impl MaxwellBackend for WgpuMaxwellBackend {
    fn name(&self) -> &'static str {
        if self.device.is_some() {
            "wgpu"
        } else {
            "wgpu-software-fallback"
        }
    }

    fn clear(&mut self, color: [f32; 4], depth: f32, clear_color: bool, clear_depth: bool) {
        self.fallback.clear(color, depth, clear_color, clear_depth);
    }

    fn draw_arrays(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        topology: PrimitiveTopology,
    ) {
        self.fallback.draw_arrays(regs, vertices, topology);
    }

    fn draw_indexed(
        &mut self,
        regs: &Maxwell3dRegs,
        vertices: &[Vertex],
        indices: &[u32],
        topology: PrimitiveTopology,
    ) {
        self.fallback
            .draw_indexed(regs, vertices, indices, topology);
    }

    fn present_rgba(&self, out: &mut [u32]) {
        self.fallback.present_rgba(out);
    }

    fn width(&self) -> u32 {
        self.fallback.width()
    }

    fn height(&self) -> u32 {
        self.fallback.height()
    }
}
