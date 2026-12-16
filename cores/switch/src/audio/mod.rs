//! Switch `audout:u` stereo 48kHz PCM audio queue.

use emu_api::AudioSink;
use std::collections::VecDeque;

pub const SWITCH_AUDIO_SAMPLE_RATE: u32 = 48_000;

pub struct AudoutDevice {
    pub sample_rate: u32,
    pub channels: u32,
    pub started: bool,
    pub queued_buffers: VecDeque<u64>,
    pub released_buffers: VecDeque<u64>,
    pub pending_samples: Vec<i16>,
}

impl Default for AudoutDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl AudoutDevice {
    pub fn new() -> Self {
        AudoutDevice {
            sample_rate: SWITCH_AUDIO_SAMPLE_RATE,
            channels: 2,
            started: false,
            queued_buffers: VecDeque::new(),
            released_buffers: VecDeque::new(),
            pending_samples: Vec::new(),
        }
    }

    pub fn append_buffer(&mut self, tag: u64, pcm_bytes: &[u8]) {
        self.queued_buffers.push_back(tag);
        for chunk in pcm_bytes.chunks_exact(2) {
            self.pending_samples
                .push(i16::from_le_bytes([chunk[0], chunk[1]]));
        }
    }

    pub fn flush_frame(&mut self, sink: &mut dyn AudioSink) {
        if !self.pending_samples.is_empty() {
            sink.push_samples(&self.pending_samples);
            self.pending_samples.clear();
        }
        while let Some(tag) = self.queued_buffers.pop_front() {
            self.released_buffers.push_back(tag);
        }
    }
}
