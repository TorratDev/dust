#[cfg(feature = "debug-views")]
use crate::debug_views;
use dust_core::gpu::{Framebuffer as DsFramebuffer, SCREEN_HEIGHT, SCREEN_WIDTH};
use emu_api::{FrameBuffer, ScreenLayout};

pub struct FrameData {
    pub fb: FrameBuffer,
    pub fps: f32,
    /// Number of frames sent to the UI so far (used by desktop benchmarks).
    pub presented: u64,
    #[cfg(feature = "debug-views")]
    pub debug: debug_views::FrameData,
}

impl FrameData {
    pub fn copy_from_ds_framebuffer(&mut self, src: &DsFramebuffer) {
        if self.fb.layout != ScreenLayout::DS {
            self.fb.resize(ScreenLayout::DS);
        }
        let screen_len = SCREEN_WIDTH * SCREEN_HEIGHT;
        self.fb.pixels[..screen_len].copy_from_slice(&src[0]);
        self.fb.pixels[screen_len..screen_len * 2].copy_from_slice(&src[1]);
    }
}

impl Default for FrameData {
    fn default() -> Self {
        FrameData {
            fb: FrameBuffer::new(ScreenLayout::DS),
            fps: 0.0,
            presented: 0,
            #[cfg(feature = "debug-views")]
            debug: debug_views::FrameData::new(),
        }
    }
}
