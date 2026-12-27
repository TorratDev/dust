const statusEl = document.getElementById("status");
const consoleSelect = document.getElementById("consoleSelect");
const romInput = document.getElementById("romInput");
const pauseBtn = document.getElementById("pauseBtn");
const resetBtn = document.getElementById("resetBtn");
const saveStateBtn = document.getElementById("saveStateBtn");
const loadStateBtn = document.getElementById("loadStateBtn");
const smokeBtn = document.getElementById("smokeBtn");
const consoleLabelEl = document.getElementById("consoleLabel");
const frameCountEl = document.getElementById("frameCount");
const fpsCounterEl = document.getElementById("fpsCounter");
const rendererLabelEl = document.getElementById("rendererLabel");
const canvas = document.getElementById("screen");

const CONSOLES = {
  0: { kind: 0, label: "DS", w: 256, h: 384, px: 256 * 384 },
  1: { kind: 1, label: "3DS", w: 400, h: 480, px: 400 * 240 + 320 * 240 },
  2: { kind: 2, label: "Switch", w: 1280, h: 720, px: 1280 * 720 },
};

const gl = canvas.getContext("webgl2", { antialias: false });
const ctx2d = gl ? null : canvas.getContext("2d");
rendererLabelEl.textContent = gl ? "WebGL2" : ctx2d ? "Canvas2D" : "None";

let wasm = null;
let exports = null;
let coreHandle = 0n;
let activeConsole = null;
let fbPtr = 0;
let fbPixels = 0;
let fbWidth = 256;
let fbHeight = 384;
let ctrStaging = null;
let audPtr = 0;
const audLen = 1600;
let paused = false;
let rafId = 0;
let buttons = 0;
let audioCtx = null;
let audioNode = null;
let hasSaveState = false;
let savedState = null;

// Telemetry state
let totalFrames = 0;
let fpsWindowFrames = 0;
let fpsWindowStart = performance.now();

// WebGL2 fullscreen quad setup for RGBA8 blitting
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
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
      throw new Error(`Shader compile error: ${gl.getShaderInfoLog(s)}`);
    }
    return s;
  };
  const prog = gl.createProgram();
  gl.attachShader(prog, compile(gl.VERTEX_SHADER, vsSrc));
  gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, fsSrc));
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    throw new Error(`Shader link error: ${gl.getProgramInfoLog(prog)}`);
  }
  gl.useProgram(prog);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
  tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
}

const KEY_MAP = {
  KeyZ: 1 << 0,
  KeyX: 1 << 1,
  KeyA: 1 << 2,
  KeyS: 1 << 3,
  KeyQ: 1 << 4,
  KeyW: 1 << 5,
  ArrowUp: 1 << 8,
  ArrowDown: 1 << 9,
  ArrowLeft: 1 << 10,
  ArrowRight: 1 << 11,
  Enter: 1 << 12,
  ShiftRight: 1 << 13,
};

window.addEventListener("keydown", (e) => {
  const mask = KEY_MAP[e.code];
  if (mask) {
    if (e.code.startsWith("Arrow")) e.preventDefault();
    buttons |= mask;
  }
});
window.addEventListener("keyup", (e) => {
  const mask = KEY_MAP[e.code];
  if (mask) buttons &= ~mask;
});
window.addEventListener("blur", () => {
  buttons = 0;
});

function setStatus(msg) {
  statusEl.textContent = msg;
}

function resetTelemetry() {
  totalFrames = 0;
  fpsWindowFrames = 0;
  fpsWindowStart = performance.now();
  frameCountEl.textContent = "0";
  fpsCounterEl.textContent = "0.0";
}

function updateSaveStateButtons() {
  const running = coreHandle !== 0n;
  if (!hasSaveState) {
    const tip = "Current dust_blood.wasm does not export dust_wasm_save_state / dust_wasm_load_state";
    saveStateBtn.disabled = true;
    loadStateBtn.disabled = true;
    saveStateBtn.title = tip;
    loadStateBtn.title = tip;
    return;
  }
  saveStateBtn.title = "Save current core state in browser memory";
  loadStateBtn.title = "Restore saved core state";
  saveStateBtn.disabled = !running;
  loadStateBtn.disabled = !running || !savedState || savedState.kind !== activeConsole?.kind;
}

async function initAudio() {
  if (!window.AudioWorkletNode || !window.AudioContext) return;
  if (!audioCtx) {
    audioCtx = new AudioContext({ sampleRate: 48000 });
    await audioCtx.audioWorklet.addModule("./audio-worklet.js");
    audioNode = new AudioWorkletNode(audioCtx, "dust-pcm-processor");
    audioNode.connect(audioCtx.destination);
  }
  if (audioCtx.state === "suspended") {
    await audioCtx.resume();
  }
}

function freeCore() {
  if (coreHandle !== 0n && exports?.dust_wasm_destroy) {
    exports.dust_wasm_destroy(coreHandle);
    coreHandle = 0n;
  }
  if (fbPtr && exports?.blood_free) {
    exports.blood_free(fbPtr, fbPixels * 4);
    fbPtr = 0;
  }
  if (audPtr && exports?.blood_free) {
    exports.blood_free(audPtr, audLen * 2);
    audPtr = 0;
  }
  ctrStaging = null;
  activeConsole = null;
  consoleLabelEl.textContent = "—";
  updateSaveStateButtons();
}

function resolveConsole(fileName) {
  const selected = consoleSelect.value;
  if (selected !== "auto") {
    return CONSOLES[Number(selected)] ?? CONSOLES[0];
  }
  const lower = fileName.toLowerCase();
  if (lower.endsWith(".nds")) return CONSOLES[0];
  if (lower.endsWith(".3dsx") || lower.endsWith(".elf") || lower.endsWith(".ncch")) return CONSOLES[1];
  return CONSOLES[2];
}

function getDisplayBytes() {
  // 3DS packs top (400x240) + bottom (320x240) tightly inside fbPixels (172,800 u32s),
  // which is smaller than the 400x480 canvas texture (192,000 u32s).
  if (activeConsole?.kind === 1) {
    const src = new Uint8Array(exports.memory.buffer, fbPtr, fbPixels * 4);
    if (!ctrStaging || ctrStaging.length !== fbWidth * fbHeight * 4) {
      ctrStaging = new Uint8Array(fbWidth * fbHeight * 4);
    }
    ctrStaging.fill(0);
    const topBytes = 400 * 240 * 4;
    ctrStaging.set(src.subarray(0, topBytes), 0);
    const bottomRowBytes = 320 * 4;
    const xOffsetBytes = 40 * 4;
    for (let y = 0; y < 240; y++) {
      const srcOff = topBytes + y * bottomRowBytes;
      const dstOff = (240 + y) * 400 * 4 + xOffsetBytes;
      ctrStaging.set(src.subarray(srcOff, srcOff + bottomRowBytes), dstOff);
    }
    return ctrStaging;
  }
  return new Uint8Array(exports.memory.buffer, fbPtr, fbWidth * fbHeight * 4);
}

function presentFrame() {
  const bytes = getDisplayBytes();
  if (gl && tex) {
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, fbWidth, fbHeight, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  } else if (ctx2d) {
    const img = new ImageData(new Uint8ClampedArray(bytes), fbWidth, fbHeight);
    ctx2d.putImageData(img, 0, 0);
  }
}

function loop() {
  if (!paused && coreHandle !== 0n) {
    exports.dust_wasm_set_input(coreHandle, buttons, 0, 0, 0, 0, 0, 0, 0);
    exports.dust_wasm_run_frame(coreHandle, fbPtr, fbPixels, audPtr, audLen);
    presentFrame();
    if (audioNode) {
      const pcm = new Int16Array(exports.memory.buffer, audPtr, audLen);
      audioNode.port.postMessage(pcm.slice());
    }

    totalFrames += 1;
    fpsWindowFrames += 1;
    frameCountEl.textContent = String(totalFrames);
    const now = performance.now();
    const elapsed = now - fpsWindowStart;
    if (elapsed >= 500) {
      const fps = (fpsWindowFrames * 1000) / elapsed;
      fpsCounterEl.textContent = fps.toFixed(1);
      fpsWindowFrames = 0;
      fpsWindowStart = now;
    }
  }
  rafId = requestAnimationFrame(loop);
}

async function boot() {
  const res = await fetch("./dust_blood.wasm");
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} fetching dust_blood.wasm`);
  }
  const mod = await WebAssembly.compile(await res.arrayBuffer());
  const imports = WebAssembly.Module.imports(mod);
  if (imports.length !== 0) {
    throw new Error(`Expected 0 WASM imports, got ${imports.length}`);
  }
  wasm = await WebAssembly.instantiate(mod, {});
  exports = wasm.exports;
  if (typeof exports.__wasm_call_ctors === "function") exports.__wasm_call_ctors();

  hasSaveState =
    typeof exports.dust_wasm_save_state === "function" &&
    typeof exports.dust_wasm_load_state === "function" &&
    typeof exports.blood_alloc === "function" &&
    typeof exports.blood_free === "function";

  smokeBtn.disabled = false;
  updateSaveStateButtons();
  const stateNote = hasSaveState ? "savestates enabled" : "savestates unavailable in this build";
  setStatus(`Ready (0 imports, no COOP/COEP required, ${stateNote}). Load a ROM or run self-test.`);
}

consoleSelect.addEventListener("change", () => {
  if (coreHandle === 0n) {
    const val = consoleSelect.value;
    const cfg = val === "auto" ? CONSOLES[0] : (CONSOLES[Number(val)] ?? CONSOLES[0]);
    canvas.width = cfg.w;
    canvas.height = cfg.h;
  }
});

romInput.addEventListener("change", async (e) => {
  const file = e.target.files?.[0];
  if (!file || !exports) return;
  await initAudio().catch(() => {});
  cancelAnimationFrame(rafId);
  freeCore();
  const cfg = resolveConsole(file.name);
  const data = new Uint8Array(await file.arrayBuffer());
  const romPtr = exports.blood_alloc(data.length, 16) >>> 0;
  new Uint8Array(exports.memory.buffer).set(data, romPtr);
  coreHandle = exports.dust_wasm_create(cfg.kind, romPtr, data.length);
  exports.blood_free(romPtr, data.length);
  if (coreHandle === 0n) {
    setStatus(`Failed to load ${file.name} as ${cfg.label}`);
    pauseBtn.disabled = true;
    resetBtn.disabled = true;
    updateSaveStateButtons();
    return;
  }
  activeConsole = cfg;
  fbWidth = cfg.w;
  fbHeight = cfg.h;
  fbPixels = cfg.px;
  canvas.width = fbWidth;
  canvas.height = fbHeight;
  fbPtr = exports.blood_alloc(fbPixels * 4, 16) >>> 0;
  audPtr = exports.blood_alloc(audLen * 2, 16) >>> 0;
  paused = false;
  pauseBtn.textContent = "Pause";
  pauseBtn.disabled = false;
  resetBtn.disabled = false;
  consoleLabelEl.textContent = cfg.label;
  resetTelemetry();
  updateSaveStateButtons();
  setStatus(`Running ${file.name} (${cfg.label}, ${data.length} bytes)`);
  rafId = requestAnimationFrame(loop);
});

pauseBtn.addEventListener("click", () => {
  paused = !paused;
  pauseBtn.textContent = paused ? "Resume" : "Pause";
  if (!paused) {
    fpsWindowFrames = 0;
    fpsWindowStart = performance.now();
  }
});

resetBtn.addEventListener("click", () => {
  if (coreHandle === 0n) return;
  const rc = exports.dust_wasm_reset(coreHandle);
  resetTelemetry();
  setStatus(rc === 0 ? `Reset ${activeConsole?.label ?? "core"}` : `Reset failed (rc=${rc})`);
});

saveStateBtn.addEventListener("click", () => {
  if (coreHandle === 0n || !hasSaveState) return;
  const neededPtr = exports.blood_alloc(8, 8) >>> 0;
  try {
    const dv = new DataView(exports.memory.buffer);
    dv.setBigUint64(neededPtr, 0n, true);
    const rc1 = exports.dust_wasm_save_state(coreHandle, 0, 0, neededPtr, 1);
    const needed = Number(new DataView(exports.memory.buffer).getBigUint64(neededPtr, true));
    if (rc1 !== -2 || needed <= 0) {
      setStatus(`Save state failed (rc=${rc1}, size=${needed})`);
      return;
    }
    const bufPtr = exports.blood_alloc(needed, 16) >>> 0;
    try {
      const rc2 = exports.dust_wasm_save_state(coreHandle, bufPtr, needed, neededPtr, 1);
      if (rc2 !== 0) {
        setStatus(`Save state copy failed (rc=${rc2})`);
        return;
      }
      const bytes = new Uint8Array(exports.memory.buffer, bufPtr, needed).slice();
      savedState = { kind: activeConsole?.kind, bytes };
      updateSaveStateButtons();
      setStatus(`Saved ${activeConsole?.label ?? "core"} state (${bytes.length} bytes)`);
    } finally {
      exports.blood_free(bufPtr, needed);
    }
  } finally {
    exports.blood_free(neededPtr, 8);
  }
});

loadStateBtn.addEventListener("click", () => {
  if (coreHandle === 0n || !hasSaveState || !savedState) return;
  if (savedState.kind !== activeConsole?.kind) {
    setStatus("Saved state belongs to a different console");
    return;
  }
  const len = savedState.bytes.length;
  const bufPtr = exports.blood_alloc(len, 16) >>> 0;
  try {
    new Uint8Array(exports.memory.buffer).set(savedState.bytes, bufPtr);
    const rc = exports.dust_wasm_load_state(coreHandle, bufPtr, len);
    setStatus(
      rc === 0
        ? `Loaded ${activeConsole?.label ?? "core"} state (${len} bytes)`
        : `Load state failed (rc=${rc})`
    );
  } finally {
    exports.blood_free(bufPtr, len);
  }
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
  setStatus(
    `DS 60f: 0x${ds} (${(t1 - t0).toFixed(1)}ms) | 3DS 60f: 0x${ctr} (${(t2 - t1).toFixed(1)}ms) | NX 60f: 0x${nx} (${(t3 - t2).toFixed(1)}ms)`
  );
});

boot().catch((err) => {
  setStatus(`Load error: ${err.message}`);
});
