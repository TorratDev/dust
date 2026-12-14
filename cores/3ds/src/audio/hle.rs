//! HLE `dsp::DSP` audio synthesizer supporting PCM8, PCM16, and 3DS DSP-ADPCM.

use crate::audio::DspBackend;
use emu_api::AudioSink;
use horizon_hle::VirtualMemory;
use std::collections::VecDeque;

/// Native 3DS DSP sample rate (~32728 Hz), ~546 stereo samples per 60 Hz frame.
pub const CTR_SAMPLE_RATE: u32 = 32_728;
pub const SAMPLES_PER_FRAME: usize = 546;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspFormat {
    Pcm8 = 0,
    Pcm16 = 1,
    Adpcm = 2,
}

#[derive(Clone, Debug)]
pub struct DspVoice {
    pub enabled: bool,
    pub format: DspFormat,
    pub addr: u32,
    pub sample_count: u32,
    pub cursor: u32,
    pub gain_left: f32,
    pub gain_right: f32,
    pub adpcm_coefs: [i16; 16],
    pub adpcm_yn1: i16,
    pub adpcm_yn2: i16,
    pub adpcm_pred_scale: u8,
}

impl Default for DspVoice {
    fn default() -> Self {
        Self {
            enabled: false,
            format: DspFormat::Pcm16,
            addr: 0,
            sample_count: 0,
            cursor: 0,
            gain_left: 1.0,
            gain_right: 1.0,
            adpcm_coefs: [0; 16],
            adpcm_yn1: 0,
            adpcm_yn2: 0,
            adpcm_pred_scale: 0,
        }
    }
}

/// Decodes a single 8-byte 3DS DSP-ADPCM frame (1 header byte + 7 data bytes = 14 samples).
pub fn decode_adpcm_block(
    block: &[u8; 8],
    coefs: &[i16; 16],
    yn1: &mut i16,
    yn2: &mut i16,
    out: &mut Vec<i16>,
) {
    let header = block[0];
    let scale = 1i32 << (header & 0xF);
    let pred_idx = ((header >> 4) & 0x7) as usize;
    let coef1 = coefs[pred_idx * 2] as i32;
    let coef2 = coefs[pred_idx * 2 + 1] as i32;

    for &byte in &block[1..8] {
        for nibble_shift in [4, 0] {
            let mut nibble = ((byte >> nibble_shift) & 0xF) as i32;
            if nibble >= 8 {
                nibble -= 16;
            }
            let sample = ((nibble * scale) << 11) + 1024 + (coef1 * (*yn1 as i32) + coef2 * (*yn2 as i32));
            let clamped = (sample >> 11).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            *yn2 = *yn1;
            *yn1 = clamped;
            out.push(clamped);
        }
    }
}

pub struct HleDsp {
    pub component_loaded: bool,
    pub pipes: [VecDeque<u8>; 4],
    pub voices: Vec<DspVoice>,
    pub frame_counter: u16,
    pub master_volume: f32,
}

impl Default for HleDsp {
    fn default() -> Self {
        Self::new()
    }
}

impl HleDsp {
    pub fn new() -> Self {
        let mut pipes = [
            VecDeque::new(),
            VecDeque::new(),
            VecDeque::new(),
            VecDeque::new(),
        ];
        // Pipe 2 (audio) starts with standard 16-word DSP shared memory base offsets (big-endian u16)
        let init_offsets: [u16; 15] = [
            0xBFFF, // frame_counter
            0x8000, // source_configs
            0x8400, // source_statuses
            0x8600, // adpcm_coefs
            0x9000, // dsp_config
            0x9200, // dsp_status
            0x9400, // final_mix_samples
            0x9800, // intermediate_mix_samples
            0x9A00, // compressor
            0x9C00, // debug
            0xA000, 0xA200, 0xA400, 0xA600, 0xA800,
        ];
        pipes[2].extend((init_offsets.len() as u16).to_le_bytes());
        for off in init_offsets {
            pipes[2].extend(off.to_le_bytes());
        }

        HleDsp {
            component_loaded: false,
            pipes,
            voices: vec![DspVoice::default(); 24],
            frame_counter: 0,
            master_volume: 1.0,
        }
    }

    fn mix_voice(&mut self, idx: usize, mem: &VirtualMemory, mix_buf: &mut [(i32, i32)]) {
        let voice = &mut self.voices[idx];
        if !voice.enabled || voice.addr == 0 || voice.sample_count == 0 {
            return;
        }
        let mut decoded = Vec::with_capacity(mix_buf.len());
        match voice.format {
            DspFormat::Pcm16 => {
                for _ in 0..mix_buf.len() {
                    if voice.cursor >= voice.sample_count {
                        voice.enabled = false;
                        break;
                    }
                    let addr = voice.addr as u64 + (voice.cursor as u64) * 2;
                    let mut b = [0u8; 2];
                    if mem.read(addr, &mut b).is_err() {
                        break;
                    }
                    decoded.push(i16::from_le_bytes(b));
                    voice.cursor += 1;
                }
            }
            DspFormat::Pcm8 => {
                for _ in 0..mix_buf.len() {
                    if voice.cursor >= voice.sample_count {
                        voice.enabled = false;
                        break;
                    }
                    let addr = voice.addr as u64 + voice.cursor as u64;
                    let mut b = [0u8; 1];
                    if mem.read(addr, &mut b).is_err() {
                        break;
                    }
                    decoded.push((b[0] as i8 as i16) << 8);
                    voice.cursor += 1;
                }
            }
            DspFormat::Adpcm => {
                while decoded.len() < mix_buf.len() {
                    if voice.cursor >= voice.sample_count {
                        voice.enabled = false;
                        break;
                    }
                    let block_idx = voice.cursor / 14;
                    let addr = voice.addr as u64 + (block_idx as u64) * 8;
                    let mut blk = [0u8; 8];
                    if mem.read(addr, &mut blk).is_err() {
                        break;
                    }
                    decode_adpcm_block(
                        &blk,
                        &voice.adpcm_coefs,
                        &mut voice.adpcm_yn1,
                        &mut voice.adpcm_yn2,
                        &mut decoded,
                    );
                    voice.cursor += 14;
                }
            }
        }

        for (i, &s) in decoded.iter().take(mix_buf.len()).enumerate() {
            let l = ((s as f32) * voice.gain_left) as i32;
            let r = ((s as f32) * voice.gain_right) as i32;
            mix_buf[i].0 += l;
            mix_buf[i].1 += r;
        }
    }
}

impl DspBackend for HleDsp {
    fn write_pipe(&mut self, channel: u8, data: &[u8]) {
        if let Some(q) = self.pipes.get_mut(channel as usize) {
            q.extend(data);
        }
    }

    fn read_pipe(&mut self, channel: u8, max_len: usize) -> Vec<u8> {
        let Some(q) = self.pipes.get_mut(channel as usize) else {
            return Vec::new();
        };
        let n = max_len.min(q.len());
        q.drain(..n).collect()
    }

    fn pipe_readable_size(&self, channel: u8) -> u16 {
        self.pipes
            .get(channel as usize)
            .map_or(0, |q| q.len().min(u16::MAX as usize) as u16)
    }

    fn load_component(&mut self, _data: &[u8], _prog_mask: u16, _data_mask: u16) -> bool {
        self.component_loaded = true;
        true
    }

    fn unload_component(&mut self) {
        self.component_loaded = false;
    }

    fn step_frame(&mut self, mem: &VirtualMemory, sink: &mut dyn AudioSink) {
        self.frame_counter = self.frame_counter.wrapping_add(1);
        let mut mix_buf = vec![(0i32, 0i32); SAMPLES_PER_FRAME];
        for v in 0..self.voices.len() {
            self.mix_voice(v, mem, &mut mix_buf);
        }
        let mut out = Vec::with_capacity(SAMPLES_PER_FRAME * 2);
        for (l, r) in mix_buf {
            let fl = ((l as f32) * self.master_volume).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            let fr = ((r as f32) * self.master_volume).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            out.push(fl);
            out.push(fr);
        }
        sink.push_samples(&out);
    }
}
