use dust_core::gpu::{
    engine_2d::{self, Engine2d, EngineA, EngineB},
    engine_3d::{self, Polygon, RenderingState, ScreenVertex},
    vram::Vram,
    Framebuffer,
};
use dust_core::utils::mem_prelude::Bytes;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// Wraps a 2D renderer to skip 2D scanline/OBJ rasterization on non-presented turbo frames,
/// while preserving full rendering whenever Engine A display capture is active.
pub struct TurboSkipRenderer2d {
    inner: Box<dyn engine_2d::Renderer>,
    skip_flag: Arc<AtomicBool>,
}

impl TurboSkipRenderer2d {
    pub fn new(inner: Box<dyn engine_2d::Renderer>, skip_flag: Arc<AtomicBool>) -> Self {
        Self { inner, skip_flag }
    }

    #[inline]
    fn should_skip(&self, engine_a: &Engine2d<EngineA>) -> bool {
        self.skip_flag.load(Ordering::Relaxed) && !engine_a.capture_control().enabled()
    }
}

impl engine_2d::Renderer for TurboSkipRenderer2d {
    fn uses_bg_obj_vram_tracking(&self) -> bool {
        self.inner.uses_bg_obj_vram_tracking()
    }

    fn uses_lcdc_vram_tracking(&self) -> bool {
        self.inner.uses_lcdc_vram_tracking()
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.inner.framebuffer()
    }

    fn start_prerendering_objs(
        &mut self,
        engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        vram: &mut Vram,
    ) {
        if !self.should_skip(engines.0) {
            self.inner.start_prerendering_objs(engines, vram);
        }
    }

    fn start_scanline(
        &mut self,
        line: u8,
        vcount: u8,
        engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        vram: &mut Vram,
    ) {
        if !self.should_skip(engines.0) {
            self.inner.start_scanline(line, vcount, engines, vram);
        }
    }

    fn finish_scanline(
        &mut self,
        line: u8,
        vcount: u8,
        engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        vram: &mut Vram,
    ) {
        if !self.should_skip(engines.0) {
            self.inner.finish_scanline(line, vcount, engines, vram);
        }
    }
}

/// Wraps a 3D `RendererTx` to skip 3D rasterization on non-presented turbo frames,
/// while preserving rendering when 3D display capture is enabled.
pub struct TurboSkipRenderer3dTx {
    inner: Box<dyn engine_3d::RendererTx>,
    skip_flag: Arc<AtomicBool>,
    capture_enabled: bool,
}

impl TurboSkipRenderer3dTx {
    pub fn new(inner: Box<dyn engine_3d::RendererTx>, skip_flag: Arc<AtomicBool>) -> Self {
        Self {
            inner,
            skip_flag,
            capture_enabled: false,
        }
    }
}

impl engine_3d::RendererTx for TurboSkipRenderer3dTx {
    fn set_capture_enabled(&mut self, capture_enabled: bool) {
        self.capture_enabled = capture_enabled;
        self.inner.set_capture_enabled(capture_enabled);
    }

    fn swap_buffers(
        &mut self,
        vert_ram: &[ScreenVertex],
        poly_ram: &[Polygon],
        state: &RenderingState,
    ) {
        self.inner.swap_buffers(vert_ram, poly_ram, state);
    }

    fn repeat_last_frame(&mut self, state: &RenderingState) {
        self.inner.repeat_last_frame(state);
    }

    fn start_rendering(
        &mut self,
        texture: &Bytes<0x8_0000>,
        tex_pal: &Bytes<0x1_8000>,
        state: &RenderingState,
    ) {
        if self.skip_flag.load(Ordering::Relaxed) && !self.capture_enabled {
            self.inner.skip_rendering();
        } else {
            self.inner.start_rendering(texture, tex_pal, state);
        }
    }

    fn skip_rendering(&mut self) {
        self.inner.skip_rendering();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dust_core::gpu::engine_3d::RendererTx;
    use dust_core::utils::zeroed_box;
    use std::sync::atomic::AtomicUsize;

    struct Mock3dTx {
        rendered: Arc<AtomicUsize>,
        skipped: Arc<AtomicUsize>,
    }

    impl engine_3d::RendererTx for Mock3dTx {
        fn set_capture_enabled(&mut self, _capture_enabled: bool) {}
        fn swap_buffers(
            &mut self,
            _vert_ram: &[ScreenVertex],
            _poly_ram: &[Polygon],
            _state: &RenderingState,
        ) {
        }
        fn repeat_last_frame(&mut self, _state: &RenderingState) {}
        fn start_rendering(
            &mut self,
            _texture: &Bytes<0x8_0000>,
            _tex_pal: &Bytes<0x1_8000>,
            _state: &RenderingState,
        ) {
            self.rendered.fetch_add(1, Ordering::Relaxed);
        }
        fn skip_rendering(&mut self) {
            self.skipped.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn turbo_skip_3d_respects_skip_and_capture() {
        let rendered = Arc::new(AtomicUsize::new(0));
        let skipped = Arc::new(AtomicUsize::new(0));
        let skip_flag = Arc::new(AtomicBool::new(true));

        let mut tx = TurboSkipRenderer3dTx::new(
            Box::new(Mock3dTx {
                rendered: Arc::clone(&rendered),
                skipped: Arc::clone(&skipped),
            }),
            Arc::clone(&skip_flag),
        );

        let tex = zeroed_box::<Bytes<0x8_0000>>();
        let pal = zeroed_box::<Bytes<0x1_8000>>();
        let state: RenderingState = unsafe { std::mem::zeroed() };

        // skip_flag = true, capture = false -> should skip
        tx.start_rendering(&tex, &pal, &state);
        assert_eq!(rendered.load(Ordering::Relaxed), 0);
        assert_eq!(skipped.load(Ordering::Relaxed), 1);

        // skip_flag = true, capture = true -> must NOT skip
        tx.set_capture_enabled(true);
        tx.start_rendering(&tex, &pal, &state);
        assert_eq!(rendered.load(Ordering::Relaxed), 1);
        assert_eq!(skipped.load(Ordering::Relaxed), 1);

        // skip_flag = false, capture = false -> must render
        tx.set_capture_enabled(false);
        skip_flag.store(false, Ordering::Relaxed);
        tx.start_rendering(&tex, &pal, &state);
        assert_eq!(rendered.load(Ordering::Relaxed), 2);
        assert_eq!(skipped.load(Ordering::Relaxed), 1);
    }
}
