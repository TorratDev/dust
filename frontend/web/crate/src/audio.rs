use dust_core::audio::OutputSample;
use js_sys::{Float32Array, Function};

pub struct Backend {
    callback: Function,
    l_buf: Vec<f32>,
    r_buf: Vec<f32>,
}

impl Backend {
    pub fn new(callback: Function) -> Self {
        Backend {
            callback,
            l_buf: Vec::new(),
            r_buf: Vec::new(),
        }
    }
}

impl dust_core::audio::Backend for Backend {
    fn handle_sample_chunk(&mut self, samples: &mut Vec<[OutputSample; 2]>) {
        self.l_buf.clear();
        self.r_buf.clear();
        self.l_buf.reserve(samples.len());
        self.r_buf.reserve(samples.len());
        #[allow(clippy::unnecessary_cast)]
        for [l, r] in samples.drain(..) {
            self.l_buf.push(l as f32 * (1.0 / 512.0) - 1.0);
            self.r_buf.push(r as f32 * (1.0 / 512.0) - 1.0);
        }
        let _ = self.callback.call2(
            &wasm_bindgen::JsValue::UNDEFINED,
            &Float32Array::from(self.l_buf.as_slice()),
            &Float32Array::from(self.r_buf.as_slice()),
        );
    }
}
