const statusEl = document.getElementById("status");
const romInput = document.getElementById("romInput");
const pauseBtn = document.getElementById("pauseBtn");
const resetBtn = document.getElementById("resetBtn");
const smokeBtn = document.getElementById("smokeBtn");
const canvas = document.getElementById("screen");

const gl = canvas.getContext("webgl2", { antialias: false });
const ctx2d = gl ? null : canvas.getContext("2d");

let wasm = null;
let exports = null;
let coreHandle = 0n;
let fbPtr = 0;
let fbPixels = 0;
let fbWidth = 256;
let fbHeight = 384;
let audPtr = 0;
let audLen = 1600;
let paused = false;
let rafId = 0;
let buttons = 0;
let audioNode = null;

// WebGL2 fullscreen quad setup for zero-overhead RGBA8 blitting
let tex = null;
if (gl) {
  const vsSrc = `#version 300 es
  out vec2 vUv;
  void main() {
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    vUv = vec2(p.x, 1.0 - p.y);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
  }`;
  const fsSrc = `#version 300 es
  precision mediump float;
  in vec2 vUv;
  uniform sampler2D uTex;
  out vec4 oColor;
  void main() { oColor = texture(uTex, vUv); }`;
  const compile = (type, src) => {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    return s;
  };
  const prog = gl.createProgram();
  gl.attachShader(prog, compile(gl.VERTEX_SHADER, vsSrc));
  gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, fsSrc));
  gl.linkProgram(prog);
  gl.useProgram(prog);
  tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
}

const KEY_MAP = {
  KeyZ: 1 << 0, KeyX: 1 << 1, KeyA: 1 << 2, KeyS: 1 << 3,
  KeyQ: 1 << 4, KeyW: 1 << 5, ArrowUp: 1 << 8, ArrowDown: 1 << 9,
  ArrowLeft: 1 << 10, ArrowRight: 1 << 11, Enter: 1 << 12, ShiftRight: 1 << 13,
};
window.addEventListener("keydown", (e) => { if (KEY_MAP[e.code]) buttons |= KEY_MAP[e.code]; });
window.addEventListener("keyup", (e) => { if (KEY_MAP[e.code]) buttons &= ~KEY_MAP[e.code]; });

async function initAudio() {
  if (audioNode || !window.AudioWorkletNode) return;
  const ctx = new AudioContext({ sampleRate: 48000 });
  await ctx.audioWorklet.addModule("./audio-worklet.js");
  audioNode = new AudioWorkletNode(ctx, "dust-pcm-processor");
  audioNode.connect(ctx.destination);
}

function freeCore() {
  if (coreHandle !== 0n && exports?.dust_wasm_destroy) {
    exports.dust_wasm_destroy(coreHandle);
    coreHandle = 0n;
  }
  if (fbPtr) { exports.blood_free(fbPtr, fbPixels * 4); fbPtr = 0; }
  if (audPtr) { exports.blood_free(audPtr, audLen * 2); audPtr = 0; }
}

function detectConsole(name) {
  const lower = name.toLowerCase();
  if (lower.endsWith(".nds")) return { kind: 0, w: 256, h: 384, px: 256 * 384 };
  if (lower.endsWith(".3dsx") || lower.endsWith(".elf") || lower.endsWith(".ncch")) return { kind: 1, w: 400, h: 480, px: 400 * 240 + 320 * 240 };
  return { kind: 2, w: 1280, h: 720, px: 1280 * 720 };
}

function loop() {
  if (!paused && coreHandle !== 0n) {
    exports.dust_wasm_set_input(coreHandle, buttons, 0, 0, 0, 0, 0, 0, 0);
    exports.dust_wasm_run_frame(coreHandle, fbPtr, fbPixels, audPtr, audLen);
    const bytes = new Uint8Array(exports.memory.buffer, fbPtr, fbWidth * fbHeight * 4);
    if (gl && tex) {
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, fbWidth, fbHeight, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    } else if (ctx2d) {
      const img = new ImageData(new Uint8ClampedArray(bytes), fbWidth, fbHeight);
      ctx2d.putImageData(img, 0, 0);
    }
    if (audioNode) {
      const pcm = new Int16Array(exports.memory.buffer, audPtr, audLen);
      audioNode.port.postMessage(pcm.slice());
    }
  }
  rafId = requestAnimationFrame(loop);
}

async function boot() {
  const res = await fetch("./dust_blood.wasm");
  const mod = await WebAssembly.compile(await res.arrayBuffer());
  const imports = WebAssembly.Module.imports(mod);
  if (imports.length !== 0) {
    throw new Error(`Expected 0 WASM imports, got ${imports.length}`);
  }
  wasm = await WebAssembly.instantiate(mod, {});
  exports = wasm.exports;
  if (typeof exports.__wasm_call_ctors === "function") exports.__wasm_call_ctors();
  statusEl.textContent = "Ready (0 imports, no COOP/COEP required). Load a ROM or run self-test.";
}

romInput.addEventListener("change", async (e) => {
  const file = e.target.files?.[0];
  if (!file || !exports) return;
  await initAudio().catch(() => {});
  cancelAnimationFrame(rafId);
  freeCore();
  const cfg = detectConsole(file.name);
  const data = new Uint8Array(await file.arrayBuffer());
  const romPtr = exports.blood_alloc(data.length, 16) >>> 0;
  new Uint8Array(exports.memory.buffer).set(data, romPtr);
  coreHandle = exports.dust_wasm_create(cfg.kind, romPtr, data.length);
  exports.blood_free(romPtr, data.length);
  if (coreHandle === 0n) {
    statusEl.textContent = `Failed to load ${file.name}`;
    return;
  }
  fbWidth = cfg.w;
  fbHeight = cfg.h;
  fbPixels = cfg.px;
  canvas.width = fbWidth;
  canvas.height = fbHeight;
  fbPtr = exports.blood_alloc(fbPixels * 4, 16) >>> 0;
  audPtr = exports.blood_alloc(audLen * 2, 16) >>> 0;
  paused = false;
  pauseBtn.disabled = false;
  resetBtn.disabled = false;
  statusEl.textContent = `Running ${file.name}`;
  rafId = requestAnimationFrame(loop);
});

pauseBtn.addEventListener("click", () => {
  paused = !paused;
  pauseBtn.textContent = paused ? "Resume" : "Pause";
});

resetBtn.addEventListener("click", () => {
  if (coreHandle !== 0n) exports.dust_wasm_reset(coreHandle);
});

smokeBtn.addEventListener("click", () => {
  if (!exports) return;
  const t0 = performance.now();
  const ds = BigInt.asUintN(64, exports.ds_wasm_60f()).toString(16);
  const t1 = performance.now();
  const ctr = BigInt.asUintN(64, exports.ctr_wasm_60f()).toString(16);
  const t2 = performance.now();
  const nx = BigInt.asUintN(64, exports.nx_wasm_60f()).toString(16);
  const t3 = performance.now();
  statusEl.textContent = `DS 60f: 0x${ds} (${(t1 - t0).toFixed(1)}ms) | 3DS 60f: 0x${ctr} (${(t2 - t1).toFixed(1)}ms) | NX 60f: 0x${nx} (${(t3 - t2).toFixed(1)}ms)`;
});

boot().catch((err) => { statusEl.textContent = `Load error: ${err.message}`; });
