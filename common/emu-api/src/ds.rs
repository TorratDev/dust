use crate::{
    Buttons, ConsoleCore, ConsoleKind, CoreError, CoreResult, FrameBuffer, FrameOutcome,
    InputState, RomMetadata, ScreenLayout,
};
use dust_core::{
    cpu,
    emu::{input::Keys, Emu, RunOutput},
    gpu::{SCREEN_HEIGHT, SCREEN_WIDTH},
    utils::{PersistentReadSavestate, PersistentWriteSavestate, ReadSavestate, WriteSavestate},
};

/// Thin adapter wrapping [`dust_core::emu::Emu`] as a [`ConsoleCore`] without modifying `core/`.
pub struct DsCoreAdapter<E: cpu::Engine> {
    emu: Emu<E>,
    prev_buttons: Buttons,
    metadata: Option<RomMetadata>,
}

impl<E: cpu::Engine> DsCoreAdapter<E> {
    pub fn new(emu: Emu<E>, metadata: Option<RomMetadata>) -> Self {
        DsCoreAdapter {
            emu,
            prev_buttons: Buttons::empty(),
            metadata,
        }
    }

    #[inline]
    pub fn emu(&self) -> &Emu<E> {
        &self.emu
    }

    #[inline]
    pub fn emu_mut(&mut self) -> &mut Emu<E> {
        &mut self.emu
    }

    #[inline]
    pub fn into_inner(self) -> Emu<E> {
        self.emu
    }

    /// Replaces the inner emulator instance using a reset/rebuild closure.
    pub fn with_reset(
        self,
        rebuild: impl FnOnce(Emu<E>) -> CoreResult<Emu<E>>,
    ) -> CoreResult<Self> {
        let metadata = self.metadata;
        let emu = rebuild(self.emu)?;
        Ok(DsCoreAdapter::new(emu, metadata))
    }
}

fn buttons_to_ds_keys(buttons: Buttons) -> Keys {
    let mut keys = Keys::empty();
    if buttons.contains(Buttons::A) {
        keys |= Keys::A;
    }
    if buttons.contains(Buttons::B) {
        keys |= Keys::B;
    }
    if buttons.contains(Buttons::SELECT) {
        keys |= Keys::SELECT;
    }
    if buttons.contains(Buttons::START) {
        keys |= Keys::START;
    }
    if buttons.contains(Buttons::RIGHT) {
        keys |= Keys::RIGHT;
    }
    if buttons.contains(Buttons::LEFT) {
        keys |= Keys::LEFT;
    }
    if buttons.contains(Buttons::UP) {
        keys |= Keys::UP;
    }
    if buttons.contains(Buttons::DOWN) {
        keys |= Keys::DOWN;
    }
    if buttons.contains(Buttons::R) {
        keys |= Keys::R;
    }
    if buttons.contains(Buttons::L) {
        keys |= Keys::L;
    }
    if buttons.contains(Buttons::X) {
        keys |= Keys::X;
    }
    if buttons.contains(Buttons::Y) {
        keys |= Keys::Y;
    }
    if buttons.contains(Buttons::DEBUG) {
        keys |= Keys::DEBUG;
    }
    keys
}

impl<E: cpu::Engine> ConsoleCore for DsCoreAdapter<E> {
    fn console_kind(&self) -> ConsoleKind {
        ConsoleKind::Ds
    }

    fn screen_layout(&self) -> ScreenLayout {
        ScreenLayout::DS
    }

    fn set_input(&mut self, input: &InputState) {
        let pressed = input.buttons.difference(self.prev_buttons);
        let released = self.prev_buttons.difference(input.buttons);
        if !pressed.is_empty() {
            self.emu.press_keys(buttons_to_ds_keys(pressed));
        }
        if !released.is_empty() {
            self.emu.release_keys(buttons_to_ds_keys(released));
        }
        self.prev_buttons = input.buttons;

        match input.touch {
            Some(pt) => self.emu.set_touch_pos([pt.x, pt.y]),
            None => self.emu.end_touch(),
        }
    }

    fn run_frame(&mut self, fb: &mut FrameBuffer) -> CoreResult<FrameOutcome> {
        let outcome = match self.emu.run() {
            RunOutput::Shutdown => FrameOutcome::Shutdown,
            _ => FrameOutcome::Finished,
        };

        if fb.layout != ScreenLayout::DS {
            fb.resize(ScreenLayout::DS);
        }
        let ds_fb = self.emu.gpu.renderer_2d().framebuffer();
        let screen_len = SCREEN_WIDTH * SCREEN_HEIGHT;
        fb.pixels[..screen_len].copy_from_slice(&ds_fb[0]);
        fb.pixels[screen_len..screen_len * 2].copy_from_slice(&ds_fb[1]);

        Ok(outcome)
    }

    fn reset(&mut self) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "dust-core reset requires rebuilding Emu via DsCoreAdapter::with_reset".to_owned(),
        ))
    }

    fn save_state(&mut self) -> CoreResult<Vec<u8>> {
        let mut contents = Vec::new();
        PersistentWriteSavestate::new(&mut contents)
            .store(&mut self.emu)
            .map_err(|err| CoreError::SavestateFailed(format!("{err:?}")))?;
        Ok(contents)
    }

    fn load_state(&mut self, data: &[u8]) -> CoreResult<()> {
        let mut savestate = PersistentReadSavestate::new(data)
            .map_err(|_| CoreError::SavestateFailed("invalid DS savestate header".to_owned()))?;
        savestate
            .load_into(&mut self.emu)
            .map_err(|err| CoreError::SavestateFailed(format!("{err:?}")))?;
        Ok(())
    }

    fn rom_metadata(&self) -> Option<&RomMetadata> {
        self.metadata.as_ref()
    }
}
