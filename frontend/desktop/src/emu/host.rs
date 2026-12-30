//! The emulator as the emulation thread holds it ([`Host`]).

use crate::input;
use dust_core::{
    cpu::Engine,
    emu::{Emu, RunOutput},
    gpu::Framebuffer,
};
use std::ops::{Deref, DerefMut};

/// The emulator, dereferencing to [`Emu`].
pub struct Host<E: Engine> {
    emu: Emu<E>,
}

impl<E: Engine> Host<E> {
    pub fn new(emu: Emu<E>) -> Self {
        Host { emu }
    }

    /// Applies keyboard/mouse changes from the UI.
    pub fn update_input(&mut self, changes: input::Changes) {
        let lid = input::LID_CLOSED;
        self.emu.press_keys(changes.pressed - lid);
        self.emu.release_keys(changes.released - lid);
        // The lid's bit is set while it's closed: "releasing" it closes the lid.
        if changes.pressed.contains(lid) {
            self.emu.release_keys(lid);
        } else if changes.released.contains(lid) {
            self.emu.press_keys(lid);
        }
        if let Some(new_touch_pos) = changes.touch_pos {
            if let Some(touch_pos) = new_touch_pos {
                self.emu.set_touch_pos(touch_pos);
            } else {
                self.emu.end_touch();
            }
        }
    }

    pub fn framebuffer(&self) -> &Framebuffer {
        self.emu.gpu.renderer_2d().framebuffer()
    }

    /// Runs one frame.
    #[cfg(not(feature = "gdb-server"))]
    pub fn run_frame(&mut self) -> RunOutput {
        self.emu.run()
    }

    /// Like [`Host::run_frame`], with the caller running the emulator (the GDB server's stepping).
    #[cfg(feature = "gdb-server")]
    pub fn run_frame_with(
        &mut self,
        run: impl FnMut(&mut Emu<E>) -> RunOutput,
    ) -> RunOutput {
        let mut run = run;
        run(&mut self.emu)
    }

    /// Replaces the emulator with the one `rebuild` makes from it (a reset).
    pub fn rebuild(self, rebuild: impl FnOnce(Emu<E>) -> Option<Emu<E>>) -> Option<Self> {
        rebuild(self.emu).map(|emu| Host { emu })
    }
}

impl<E: Engine> Deref for Host<E> {
    type Target = Emu<E>;

    fn deref(&self) -> &Self::Target {
        &self.emu
    }
}

impl<E: Engine> DerefMut for Host<E> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.emu
    }
}
