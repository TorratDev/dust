use crate::ConsoleKind;

/// Pixel dimensions of a single emulated screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScreenDimensions {
    pub width: u32,
    pub height: u32,
}

impl ScreenDimensions {
    #[inline]
    pub const fn new(width: u32, height: u32) -> Self {
        ScreenDimensions { width, height }
    }

    #[inline]
    pub const fn pixel_count(self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Screen arrangement for a console.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenLayout {
    Single(ScreenDimensions),
    DualVertical {
        top: ScreenDimensions,
        bottom: ScreenDimensions,
    },
}

impl ScreenLayout {
    /// Nintendo DS: dual 256×192 screens stacked vertically.
    pub const DS: Self = ScreenLayout::DualVertical {
        top: ScreenDimensions::new(256, 192),
        bottom: ScreenDimensions::new(256, 192),
    };

    /// Nintendo 3DS: 400×240 top screen + 320×240 bottom screen.
    pub const CTR: Self = ScreenLayout::DualVertical {
        top: ScreenDimensions::new(400, 240),
        bottom: ScreenDimensions::new(320, 240),
    };

    /// Nintendo Switch handheld mode: 1280×720.
    pub const NX_HANDHELD: Self = ScreenLayout::Single(ScreenDimensions::new(1280, 720));

    /// Nintendo Switch docked mode: 1920×1080.
    pub const NX_DOCKED: Self = ScreenLayout::Single(ScreenDimensions::new(1920, 1080));

    /// Default layout for a given console.
    #[inline]
    pub const fn for_console(kind: ConsoleKind) -> Self {
        match kind {
            ConsoleKind::Ds => Self::DS,
            ConsoleKind::Ctr => Self::CTR,
            ConsoleKind::Nx => Self::NX_HANDHELD,
        }
    }

    /// Bounding canvas dimensions `(width, height)` when screens are stacked vertically.
    #[inline]
    pub const fn canvas_size(self) -> (u32, u32) {
        match self {
            ScreenLayout::Single(s) => (s.width, s.height),
            ScreenLayout::DualVertical { top, bottom } => {
                let w = if top.width >= bottom.width {
                    top.width
                } else {
                    bottom.width
                };
                (w, top.height + bottom.height)
            }
        }
    }

    /// Total number of pixels stored across all screens in `FrameBuffer::pixels`.
    #[inline]
    pub const fn total_pixels(self) -> usize {
        match self {
            ScreenLayout::Single(s) => s.pixel_count(),
            ScreenLayout::DualVertical { top, bottom } => top.pixel_count() + bottom.pixel_count(),
        }
    }

    /// Number of screens in this layout (1 or 2).
    #[inline]
    pub const fn screen_count(self) -> usize {
        match self {
            ScreenLayout::Single(_) => 1,
            ScreenLayout::DualVertical { .. } => 2,
        }
    }

    /// Dimensions of screen `index`, if present.
    #[inline]
    pub const fn screen_dims(self, index: usize) -> Option<ScreenDimensions> {
        match (self, index) {
            (ScreenLayout::Single(s), 0) => Some(s),
            (ScreenLayout::DualVertical { top, .. }, 0) => Some(top),
            (ScreenLayout::DualVertical { bottom, .. }, 1) => Some(bottom),
            _ => None,
        }
    }
}

/// Dynamic multi-console framebuffer storing packed RGBA8 (`0xAABBGGRR` in little-endian `[u8; 4]`) pixels.
#[derive(Clone, Debug)]
pub struct FrameBuffer {
    pub layout: ScreenLayout,
    pub pixels: Vec<u32>,
}

impl Default for FrameBuffer {
    fn default() -> Self {
        Self::new(ScreenLayout::DS)
    }
}

impl FrameBuffer {
    pub fn new(layout: ScreenLayout) -> Self {
        FrameBuffer {
            layout,
            pixels: vec![0; layout.total_pixels()],
        }
    }

    pub fn for_console(kind: ConsoleKind) -> Self {
        Self::new(ScreenLayout::for_console(kind))
    }

    pub fn resize(&mut self, layout: ScreenLayout) {
        self.layout = layout;
        self.pixels.resize(layout.total_pixels(), 0);
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    fn screen_range(&self, index: usize) -> Option<(usize, usize)> {
        match (self.layout, index) {
            (ScreenLayout::Single(s), 0) => Some((0, s.pixel_count())),
            (ScreenLayout::DualVertical { top, .. }, 0) => Some((0, top.pixel_count())),
            (ScreenLayout::DualVertical { top, bottom }, 1) => {
                let start = top.pixel_count();
                Some((start, start + bottom.pixel_count()))
            }
            _ => None,
        }
    }

    pub fn screen_pixels(&self, index: usize) -> Option<&[u32]> {
        let (start, end) = self.screen_range(index)?;
        self.pixels.get(start..end)
    }

    pub fn screen_pixels_mut(&mut self, index: usize) -> Option<&mut [u32]> {
        let (start, end) = self.screen_range(index)?;
        self.pixels.get_mut(start..end)
    }

    /// Returns a zero-copy RGBA8 byte view of `pixels` on little-endian hosts when all screens share the same width.
    pub fn as_rgba_bytes(&self) -> Option<&[u8]> {
        #[cfg(target_endian = "little")]
        {
            let uniform_width = match self.layout {
                ScreenLayout::Single(_) => true,
                ScreenLayout::DualVertical { top, bottom } => top.width == bottom.width,
            };
            if uniform_width {
                // SAFETY: `u32` has no padding bytes, `u8` has alignment 1, little-endian layout
                // matches RGBA8 (`0xAABBGGRR` -> `[R, G, B, A]`), and `self.pixels.len() * 4`
                // cannot exceed `isize::MAX` because `self.pixels` is a valid `Vec<u32>`.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        self.pixels.as_ptr().cast::<u8>(),
                        self.pixels.len() * 4,
                    )
                };
                return Some(bytes);
            }
        }
        None
    }

    /// Writes the framebuffer into an RGBA8 canvas buffer of size `canvas_size()` and returns `(width, height)`.
    ///
    /// When top and bottom screens have different widths (such as 3DS 400×240 + 320×240),
    /// narrower screens are horizontally centered over opaque black (`[0, 0, 0, 255]`) borders.
    pub fn write_to_rgba_canvas(&self, out: &mut Vec<u8>) -> (u32, u32) {
        let (canvas_w, canvas_h) = self.layout.canvas_size();
        let byte_len = canvas_w as usize * canvas_h as usize * 4;
        out.resize(byte_len, 0);

        match self.layout {
            ScreenLayout::Single(_) => {
                copy_u32_pixels_to_rgba(&self.pixels, out);
            }
            ScreenLayout::DualVertical { top, bottom } if top.width == bottom.width => {
                copy_u32_pixels_to_rgba(&self.pixels, out);
            }
            ScreenLayout::DualVertical { top, bottom } => {
                // Fill opaque black background for pillarbox margins.
                for chunk in out.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&[0, 0, 0, 0xFF]);
                }

                let top_pixels = self.screen_pixels(0).unwrap_or(&[]);
                blit_centered_screen(
                    top_pixels,
                    top.width as usize,
                    top.height as usize,
                    canvas_w as usize,
                    0,
                    out,
                );

                let bottom_pixels = self.screen_pixels(1).unwrap_or(&[]);
                blit_centered_screen(
                    bottom_pixels,
                    bottom.width as usize,
                    bottom.height as usize,
                    canvas_w as usize,
                    top.height as usize,
                    out,
                );
            }
        }

        (canvas_w, canvas_h)
    }
}

fn copy_u32_pixels_to_rgba(src: &[u32], dst: &mut [u8]) {
    let count = src.len().min(dst.len() / 4);
    #[cfg(target_endian = "little")]
    {
        let byte_len = count * 4;
        // SAFETY: `count <= src.len()`, `u32` has no padding bytes, `u8` has alignment 1,
        // little-endian layout matches RGBA8, and `byte_len <= src.len() * 4 <= isize::MAX`.
        let src_bytes = unsafe { std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), byte_len) };
        dst[..byte_len].copy_from_slice(src_bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for (pixel, chunk) in src[..count].iter().zip(dst.chunks_exact_mut(4)) {
            chunk.copy_from_slice(&pixel.to_le_bytes());
        }
    }
}

fn blit_centered_screen(
    src: &[u32],
    src_w: usize,
    src_h: usize,
    canvas_w: usize,
    y_offset: usize,
    dst: &mut [u8],
) {
    let x_offset = (canvas_w.saturating_sub(src_w)) / 2;
    for y in 0..src_h {
        let src_row_start = y * src_w;
        let Some(src_row) = src.get(src_row_start..src_row_start + src_w) else {
            break;
        };
        let dst_row_start = ((y_offset + y) * canvas_w + x_offset) * 4;
        let Some(dst_row) = dst.get_mut(dst_row_start..dst_row_start + src_w * 4) else {
            break;
        };
        copy_u32_pixels_to_rgba(src_row, dst_row);
    }
}
