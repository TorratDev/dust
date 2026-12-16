//! Screenshots of both screens (top above bottom, 256x384).

use crate::{session::CoreBackend, Error, Session};
use dust_core::gpu::{Framebuffer, SCREEN_HEIGHT, SCREEN_WIDTH};
use emu_api::ScreenLayout;

pub const SCREENSHOT_WIDTH: u32 = SCREEN_WIDTH as u32;
pub const SCREENSHOT_HEIGHT: u32 = 2 * SCREEN_HEIGHT as u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFormat {
    /// 3 bytes per pixel, rows top to bottom.
    #[default]
    RawRgb,
    /// 8-bit RGB PNG.
    Png,
    /// 1 byte of luma per pixel (BT.601 weights), rows top to bottom.
    RawGray,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
    pub data: Vec<u8>,
}

/// Framebuffer pixels are 0xAABBGGRR; the top screen comes first.
pub(crate) fn framebuffer_rgb(framebuffer: &Framebuffer) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(framebuffer.len() * framebuffer[0].len() * 3);
    for &pixel in framebuffer.iter().flatten() {
        rgb.extend_from_slice(&pixel.to_le_bytes()[..3]);
    }
    rgb
}

/// Averages `factor`x`factor` blocks (pixels past the last whole block are dropped), then
/// converts to `format` (`RawRgb` or `RawGray`).
fn scaled_rows(rows: &[&[u32]], src_width: usize, gray: bool, factor: u32) -> (u32, u32, Vec<u8>) {
    let factor = factor.max(1) as usize;
    let (width, height) = (src_width / factor, rows.len() / factor);
    let channels = if gray { 1 } else { 3 };
    let mut out = Vec::with_capacity(width * height * channels);
    let area = (factor * factor) as u32;
    for by in 0..height {
        for bx in 0..width {
            let mut sum = [0u32; 3];
            for row in &rows[by * factor..(by + 1) * factor] {
                for &pixel in &row[bx * factor..(bx + 1) * factor] {
                    let [r, g, b, _] = pixel.to_le_bytes();
                    sum[0] += r as u32;
                    sum[1] += g as u32;
                    sum[2] += b as u32;
                }
            }
            let [r, g, b] = sum.map(|c| (c + area / 2) / area);
            if gray {
                out.push(((299 * r + 587 * g + 114 * b + 500) / 1000) as u8);
            } else {
                out.extend_from_slice(&[r as u8, g as u8, b as u8]);
            }
        }
    }
    (width as u32, height as u32, out)
}

fn console_fb_canvas(fb: &emu_api::FrameBuffer) -> (u32, u32, Vec<u32>) {
    let (width, height) = fb.layout.canvas_size();
    let w = width as usize;
    let h = height as usize;
    let mut canvas = vec![0xFF00_0000u32; w * h];
    match fb.layout {
        ScreenLayout::Single(s) => {
            let sw = s.width as usize;
            let sh = s.height as usize;
            for y in 0..sh.min(h) {
                let src_off = y * sw;
                let dst_off = y * w;
                let n = sw.min(w);
                if src_off + n <= fb.pixels.len() {
                    canvas[dst_off..dst_off + n].copy_from_slice(&fb.pixels[src_off..src_off + n]);
                }
            }
        }
        ScreenLayout::DualVertical { top, bottom } => {
            let tw = top.width as usize;
            let th = top.height as usize;
            let tx_off = (w.saturating_sub(tw)) / 2;
            for y in 0..th {
                let src_off = y * tw;
                let dst_off = y * w + tx_off;
                if src_off + tw <= fb.pixels.len() && dst_off + tw <= canvas.len() {
                    canvas[dst_off..dst_off + tw].copy_from_slice(&fb.pixels[src_off..src_off + tw]);
                }
            }
            let bw = bottom.width as usize;
            let bh = bottom.height as usize;
            let bx_off = (w.saturating_sub(bw)) / 2;
            let top_pixels = top.pixel_count();
            for y in 0..bh {
                let src_off = top_pixels + y * bw;
                let dst_off = (th + y) * w + bx_off;
                if src_off + bw <= fb.pixels.len() && dst_off + bw <= canvas.len() {
                    canvas[dst_off..dst_off + bw].copy_from_slice(&fb.pixels[src_off..src_off + bw]);
                }
            }
        }
    }
    (width, height, canvas)
}

pub(crate) fn encode_png(rgb: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut png_data = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_data, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    // Writing to a Vec can't fail and the data length matches the header.
    let mut writer = encoder.write_header().expect("couldn't write PNG header");
    writer
        .write_image_data(rgb)
        .expect("couldn't write PNG data");
    writer.finish().expect("couldn't finish PNG");
    png_data
}

impl Session {
    /// The last finished frame (or, right after loading a state, the frame stored in it).
    pub fn framebuffer(&self) -> &Framebuffer {
        match (&self.screen_override, &self.backend) {
            (Some(framebuffer), _) => framebuffer,
            (None, CoreBackend::Ds(emu)) => emu.gpu.renderer_2d().framebuffer(),
            (None, CoreBackend::Console { .. }) => {
                panic!("framebuffer() is only available for DS sessions")
            }
        }
    }

    pub fn screenshot(&self, format: ImageFormat) -> Result<Image, Error> {
        if format == ImageFormat::RawGray {
            return self.observe_screen(true, 1);
        }
        match &self.backend {
            CoreBackend::Ds(_) => {
                let rgb = framebuffer_rgb(self.framebuffer());
                Ok(Image {
                    width: SCREENSHOT_WIDTH,
                    height: SCREENSHOT_HEIGHT,
                    format,
                    data: match format {
                        ImageFormat::Png => encode_png(&rgb, SCREENSHOT_WIDTH, SCREENSHOT_HEIGHT),
                        _ => rgb,
                    },
                })
            }
            CoreBackend::Console { last_frame, .. } => {
                let (width, height, canvas) = console_fb_canvas(last_frame);
                let mut rgb = Vec::with_capacity(canvas.len() * 3);
                for &pixel in &canvas {
                    rgb.extend_from_slice(&pixel.to_le_bytes()[..3]);
                }
                Ok(Image {
                    width,
                    height,
                    format,
                    data: match format {
                        ImageFormat::Png => encode_png(&rgb, width, height),
                        _ => rgb,
                    },
                })
            }
        }
    }

    /// Raw pixels for an observation: `RawGray` if `grayscale`, else `RawRgb`, shrunk by
    /// averaging `downscale`x`downscale` blocks (0 or 1 = full size).
    pub fn observe_screen(&self, grayscale: bool, downscale: u32) -> Result<Image, Error> {
        let (width, height, data) = match &self.backend {
            CoreBackend::Ds(_) => {
                if downscale > SCREENSHOT_WIDTH {
                    return Err(Error::InvalidArgument(format!(
                        "downscale {downscale} is larger than the {SCREENSHOT_WIDTH}-pixel screen width"
                    )));
                }
                let rows: Vec<&[u32]> = self
                    .framebuffer()
                    .iter()
                    .flat_map(|screen| screen.chunks_exact(SCREEN_WIDTH))
                    .collect();
                scaled_rows(&rows, SCREEN_WIDTH, grayscale, downscale)
            }
            CoreBackend::Console { last_frame, .. } => {
                let (src_w, _src_h, canvas) = console_fb_canvas(last_frame);
                if downscale > src_w {
                    return Err(Error::InvalidArgument(format!(
                        "downscale {downscale} is larger than the {src_w}-pixel screen width"
                    )));
                }
                let rows: Vec<&[u32]> = canvas.chunks_exact(src_w as usize).collect();
                scaled_rows(&rows, src_w as usize, grayscale, downscale)
            }
        };
        Ok(Image {
            width,
            height,
            format: if grayscale {
                ImageFormat::RawGray
            } else {
                ImageFormat::RawRgb
            },
            data,
        })
    }
}
