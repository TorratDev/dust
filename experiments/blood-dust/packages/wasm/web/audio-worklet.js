class DustPcmProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.ring = new Float32Array(32768);
    this.r = 0;
    this.w = 0;
    this.port.onmessage = (e) => {
      const pcm = e.data;
      if (!pcm || typeof pcm.length !== "number" || pcm.length === 0) return;
      for (let i = 0; i < pcm.length; i++) {
        const nextW = (this.w + 1) & 32767;
        if (nextW === this.r) {
          this.r = (this.r + 1) & 32767;
        }
        this.ring[this.w] = pcm[i] / 32768.0;
        this.w = nextW;
      }
    };
  }
  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const chL = out[0];
    const chR = out[1] || chL;
    for (let i = 0; i < chL.length; i++) {
      if (this.r !== this.w) {
        const sL = this.ring[this.r]; this.r = (this.r + 1) & 32767;
        const sR = this.r !== this.w ? this.ring[this.r] : sL;
        if (this.r !== this.w) this.r = (this.r + 1) & 32767;
        chL[i] = sL;
        chR[i] = sR;
      } else {
        chL[i] = 0;
        chR[i] = 0;
      }
    }
    return true;
  }
}
registerProcessor("dust-pcm-processor", DustPcmProcessor);
