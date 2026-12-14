pub mod hle;

use emu_api::AudioSink;
use horizon_hle::VirtualMemory;

pub use hle::{decode_adpcm_block, DspFormat, DspVoice, HleDsp};

/// Trait boundary for 3DS DSP audio backends (HLE DSP by default, or optional Teakra LLE later).
pub trait DspBackend: Send {
    fn write_pipe(&mut self, channel: u8, data: &[u8]);
    fn read_pipe(&mut self, channel: u8, max_len: usize) -> Vec<u8>;
    fn pipe_readable_size(&self, channel: u8) -> u16;
    fn load_component(&mut self, data: &[u8], prog_mask: u16, data_mask: u16) -> bool;
    fn unload_component(&mut self);
    fn step_frame(&mut self, mem: &VirtualMemory, sink: &mut dyn AudioSink);
}
