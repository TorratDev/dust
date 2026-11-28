//! `dust-agent`: drive dust's emulator core from programs.
//!
//! A [`Session`] owns one emulator instance (soft sync 2D + soft 3D renderers, no audio output)
//! and advances it only when asked to. `Session` is not `Send`; servers create and use each one on
//! its own thread (see `dust-agent-grpc`).

mod breakpoints;
mod input;
pub mod memory;
mod rtc;
mod screen;
mod session;
mod soft_renderer_3d;
mod states;

/// The logger dust-core's `log` feature makes constructors take; sessions discard their logs.
#[cfg(feature = "log")]
pub(crate) fn logger() -> slog::Logger {
    slog::Logger::root(slog::Discard, slog::o!())
}

pub use breakpoints::{
    HitHandler, Hook, HookHit, HookKind, MemRange, MAX_HOOK_READ_LEN, MAX_WATCH_SIZE,
};
pub use input::{keys_from_desmume_mask, InputStep, Keys, LID_CLOSED, TOUCH_HEIGHT, TOUCH_WIDTH};
pub use memory::{Cpu, Regs, WatchChange};
pub use screen::{Image, ImageFormat, SCREENSHOT_HEIGHT, SCREENSHOT_WIDTH};
pub use session::{Control, Error, Session, SessionOptions, Status, StepResult};
pub use states::{SaveFormat, StateBytes};
