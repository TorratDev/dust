// Stereo PCM ring + linear resampler from the core's native rate (DS/3DS
// ~32768 Hz, Switch 48000 Hz) to the AudioContext rate.
class DustPcmProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.size = 32768;
    this.mask = this.size - 1;
    this.ringL = new Float32Array(this.size);
    this.ringR = new Float32Array(this.size);
    this.r = 0;
    this.w = 0;
    this.count = 0;
    this.srcRate = 32768;
    this.phase = 0;
    this.havePrev = false;
    this.prevL = 0;
    this.prevR = 0;
    this.port.onmessage = (e) => this.onMessage(e.data);
  }

  reset() {
    this.r = 0;
    this.w = 0;
    this.count = 0;
    this.phase = 0;
    this.havePrev = false;
    this.prevL = 0;
    this.prevR = 0;
  }

  onMessage(data) {
    if (!data) return;
    if (typeof data.length === "number" && data.length > 0) {
      this.pushPcm(data);
      return;
    }
    if (data.type === "config") {
      if (typeof data.sampleRate === "number" && data.sampleRate > 0) {
        this.srcRate = data.sampleRate;
      }
      this.reset();
    } else if (data.type === "reset") {
      this.reset();
    } else if (data.type === "pcm" && data.pcm) {
      this.pushPcm(data.pcm);
    }
  }

  pushPcm(pcm) {
    const frames = (pcm.length / 2) | 0;
    // Bound queued latency (~125 ms at 32 kHz) so catch-up frames/backpressure
    // cannot leave audio trailing video; on overflow drop to half and resync.
    const maxQueued = 4096;
    if (this.count + frames > maxQueued) {
      const keep = Math.max(0, (maxQueued >> 1) - frames);
      if (this.count > keep) {
        const drop = this.count - keep;
        this.r = (this.r + drop) & this.mask;
        this.count -= drop;
        this.havePrev = false;
        this.phase = 0;
      }
    }
    for (let i = 0; i < frames; i++) {
      if (this.count === this.size) {
        // Absolute ring guard; restart interpolation after dropping oldest.
        this.r = (this.r + 1) & this.mask;
        this.count--;
        this.havePrev = false;
        this.phase = 0;
      }
      this.ringL[this.w] = pcm[i * 2] / 32768.0;
      this.ringR[this.w] = pcm[i * 2 + 1] / 32768.0;
      this.w = (this.w + 1) & this.mask;
      this.count++;
    }
  }

  popIntoPrev() {
    this.prevL = this.ringL[this.r];
    this.prevR = this.ringR[this.r];
    this.r = (this.r + 1) & this.mask;
    this.count--;
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const chL = out[0];
    const chR = out[1] || chL;
    const ratio = this.srcRate / sampleRate;
    for (let i = 0; i < chL.length; i++) {
      if (!this.havePrev) {
        if (this.count === 0) {
          chL[i] = 0;
          if (chR !== chL) chR[i] = 0;
          continue;
        }
        this.popIntoPrev();
        this.phase = 0;
        this.havePrev = true;
      }
      let underrun = false;
      while (this.phase >= 1) {
        if (this.count === 0) {
          underrun = true;
          break;
        }
        this.popIntoPrev();
        this.phase -= 1;
      }
      if (underrun || this.count === 0) {
        // Underrun: emit silence and re-seed interpolation on the next packet.
        this.havePrev = false;
        this.phase = 0;
        chL[i] = 0;
        if (chR !== chL) chR[i] = 0;
        continue;
      }
      const nextL = this.ringL[this.r];
      const nextR = this.ringR[this.r];
      chL[i] = this.prevL + (nextL - this.prevL) * this.phase;
      if (chR !== chL) {
        chR[i] = this.prevR + (nextR - this.prevR) * this.phase;
      }
      this.phase += ratio;
    }
    return true;
  }
}
registerProcessor("dust-pcm-processor", DustPcmProcessor);
