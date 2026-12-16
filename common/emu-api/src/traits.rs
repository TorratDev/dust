use crate::{ConsoleKind, FrameBuffer, InputState, RomMetadata, ScreenLayout};
use std::fmt;

/// Errors returned by [`ConsoleCore`] operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreError {
    Unsupported(String),
    SavestateFailed(String),
    InvalidState(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::Unsupported(msg) => write!(f, "unsupported: {msg}"),
            CoreError::SavestateFailed(msg) => write!(f, "savestate failed: {msg}"),
            CoreError::InvalidState(msg) => write!(f, "invalid state: {msg}"),
        }
    }
}

impl std::error::Error for CoreError {}

pub type CoreResult<T> = Result<T, CoreError>;

/// Outcome of running a single emulated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    Finished,
    Shutdown,
}

/// Audio output sink driven by a console core.
pub trait AudioSink: Send {
    fn push_samples(&mut self, stereo_i16: &[i16]);
    fn sample_rate(&self) -> u32;
}

/// No-op audio sink for headless or muted runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullAudioSink {
    pub sample_rate: u32,
}

impl NullAudioSink {
    pub const fn new(sample_rate: u32) -> Self {
        NullAudioSink { sample_rate }
    }
}

impl AudioSink for NullAudioSink {
    fn push_samples(&mut self, _stereo_i16: &[i16]) {}

    fn sample_rate(&self) -> u32 {
        if self.sample_rate == 0 {
            48_000
        } else {
            self.sample_rate
        }
    }
}

/// Common frontend-facing interface implemented by all console backends.
pub trait ConsoleCore {
    fn console_kind(&self) -> ConsoleKind;
    fn screen_layout(&self) -> ScreenLayout;
    fn set_input(&mut self, input: &InputState);
    fn run_frame(&mut self, fb: &mut FrameBuffer) -> CoreResult<FrameOutcome>;
    fn reset(&mut self) -> CoreResult<()>;
    fn save_state(&mut self) -> CoreResult<Vec<u8>>;
    fn load_state(&mut self, data: &[u8]) -> CoreResult<()>;
    fn rom_metadata(&self) -> Option<&RomMetadata>;

    fn read_memory(&self, _addr: u64, _len: usize) -> CoreResult<Vec<u8>> {
        Err(CoreError::Unsupported("memory read not supported".into()))
    }

    fn write_memory(&mut self, _addr: u64, _data: &[u8]) -> CoreResult<()> {
        Err(CoreError::Unsupported("memory write not supported".into()))
    }
}
