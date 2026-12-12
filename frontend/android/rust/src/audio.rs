use dust_core::audio::{self, OutputSample};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

const RING_FRAMES: usize = 4096;
const RING_SAMPLES: usize = RING_FRAMES * 2;
const RING_MASK: usize = RING_SAMPLES - 1;

/// Lock-free SPSC ring buffer for stereo i16 audio samples (32,768 Hz).
pub struct AudioRing {
    buf: Box<[std::sync::atomic::AtomicI16; RING_SAMPLES]>,
    write_pos: AtomicUsize,
    read_pos: AtomicUsize,
    turbo_active: AtomicBool,
    muted: AtomicBool,
}

impl AudioRing {
    pub fn new() -> Arc<Self> {
        let vec: Vec<std::sync::atomic::AtomicI16> = (0..RING_SAMPLES)
            .map(|_| std::sync::atomic::AtomicI16::new(0))
            .collect();
        let boxed: Box<[std::sync::atomic::AtomicI16]> = vec.into_boxed_slice();
        let buf: Box<[std::sync::atomic::AtomicI16; RING_SAMPLES]> =
            boxed.try_into().ok().unwrap();
        Arc::new(Self {
            buf,
            write_pos: AtomicUsize::new(0),
            read_pos: AtomicUsize::new(0),
            turbo_active: AtomicBool::new(false),
            muted: AtomicBool::new(false),
        })
    }

    pub fn set_turbo(&self, turbo: bool) {
        self.turbo_active.store(turbo, Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    #[inline]
    pub fn available_read(&self) -> usize {
        self.write_pos
            .load(Ordering::Acquire)
            .wrapping_sub(self.read_pos.load(Ordering::Acquire))
    }

    pub fn push_samples(&self, samples: &[[OutputSample; 2]]) {
        if self.muted.load(Ordering::Relaxed) {
            return;
        }
        let w = self.write_pos.load(Ordering::Relaxed);
        let r = self.read_pos.load(Ordering::Acquire);
        let free = RING_SAMPLES - w.wrapping_sub(r);

        // In turbo mode, drop excess samples rather than blocking or growing memory.
        let max_frames = free / 2;
        if max_frames == 0 {
            return;
        }
        let to_write = samples.len().min(max_frames);
        let mut idx = w;
        for &[l, r_s] in &samples[..to_write] {
            let l_i16 = ((l as i32 - 512) << 6).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let r_i16 = ((r_s as i32 - 512) << 6).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            self.buf[idx & RING_MASK].store(l_i16, Ordering::Relaxed);
            self.buf[(idx + 1) & RING_MASK].store(r_i16, Ordering::Relaxed);
            idx = idx.wrapping_add(2);
        }
        self.write_pos.store(idx, Ordering::Release);
    }

    pub fn pop_into(&self, out: &mut [i16]) {
        let r = self.read_pos.load(Ordering::Relaxed);
        let w = self.write_pos.load(Ordering::Acquire);
        let avail = w.wrapping_sub(r);
        let count = out.len().min(avail);
        let mut idx = r;
        for sample in &mut out[..count] {
            *sample = self.buf[idx & RING_MASK].load(Ordering::Relaxed);
            idx = idx.wrapping_add(1);
        }
        if count < out.len() {
            out[count..].fill(0);
        }
        self.read_pos.store(idx, Ordering::Release);
    }
}

pub struct AndroidAudioBackend {
    ring: Arc<AudioRing>,
}

impl AndroidAudioBackend {
    pub fn new(ring: Arc<AudioRing>) -> Self {
        Self { ring }
    }
}

impl audio::Backend for AndroidAudioBackend {
    fn handle_sample_chunk(&mut self, samples: &mut Vec<[OutputSample; 2]>) {
        self.ring.push_samples(samples);
        samples.clear();
    }
}

#[cfg(target_os = "android")]
pub struct AudioOutput {
    stream: Option<ndk::audio::AudioStream>,
}

#[cfg(target_os = "android")]
impl AudioOutput {
    pub fn start(ring: Arc<AudioRing>) -> Self {
        use ndk::audio::{
            AudioCallbackResult, AudioDirection, AudioFormat, AudioPerformanceMode,
            AudioStreamBuilder,
        };

        let builder = match AudioStreamBuilder::new() {
            Ok(b) => b,
            Err(err) => {
                log::warn!("AAudio builder failed: {err:?}; running muted");
                return Self { stream: None };
            }
        };

        let result = builder
            .direction(AudioDirection::Output)
            .sample_rate(32_768)
            .channel_count(2)
            .format(AudioFormat::PCM_I16)
            .performance_mode(AudioPerformanceMode::LowLatency)
            .data_callback(Box::new(move |_stream, data, num_frames| {
                let sample_count = num_frames as usize * 2;
                let slice =
                    unsafe { std::slice::from_raw_parts_mut(data as *mut i16, sample_count) };
                ring.pop_into(slice);
                AudioCallbackResult::Continue
            }))
            .open_stream();

        match result {
            Ok(stream) => {
                if let Err(err) = stream.request_start() {
                    log::warn!("AAudio request_start failed: {err:?}");
                }
                Self {
                    stream: Some(stream),
                }
            }
            Err(err) => {
                log::warn!("AAudio open_stream failed: {err:?}; running muted");
                Self { stream: None }
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Some(ref stream) = self.stream {
            if paused {
                let _ = stream.request_pause();
            } else {
                let _ = stream.request_start();
            }
        }
    }
}

#[cfg(target_os = "android")]
impl Drop for AudioOutput {
    fn drop(&mut self) {
        if let Some(stream) = self.stream.take() {
            let _ = stream.request_stop();
        }
    }
}

#[cfg(not(target_os = "android"))]
pub struct AudioOutput;

#[cfg(not(target_os = "android"))]
impl AudioOutput {
    pub fn start(_ring: Arc<AudioRing>) -> Self {
        Self
    }
    pub fn set_paused(&self, _paused: bool) {}
}
