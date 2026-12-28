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
const audioLabelEl = document.getElementById("audioLabel");
const fbLabelEl = document.getElementById("fbLabel");
const frameHashEl = document.getElementById("frameHash");
const canvas = document.getElementById("screen");

// DS frame rate is 59.826 Hz; keep emulated time aligned to real time.
const EMU_FPS = 59.82600195;
const FRAME_MS = 1000 / EMU_FPS;
const MAX_FRAMES_PER_RAF = 3;

const CONSOLES = {
  0: { kind: 0, label: "DS", w: 256, h: 384, px: 256 * 384, sampleRate: 32768, audioSamples: 547 * 2 },
  1: { kind: 1, label: "3DS", w: 400, h: 480, px: 400 * 240 + 320 * 240, sampleRate: 32728, audioSamples: 546 * 2 },
  2: { kind: 2, label: "Switch", w: 1280, h: 720, px: 1280 * 720, sampleRate: 48000, audioSamples: 800 * 2 },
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
let audLen = 1092;
let audioActive = false;
let audioResetPending = false;
let paused = false;
let rafId = 0;
let buttons = 0;
let touchDown = false;
let touchX = 0;
let touchY = 0;
let activePointerId = null;
let mouseDown = false;
let activeTouchId = null;
let audioCtx = null;
let audioNode = null;
let hasSaveState = false;
let savedState = null;

// Telemetry state
let totalFrames = 0;
let fpsWindowFrames = 0;
let fpsWindowStart = performance.now();

// Fixed-timestep pacing state: one DS frame is FRAME_MS of wall time.
let pacingAccMs = FRAME_MS;
let pacingLastTs = 0;
let pacingArmed = false;

function resetPacing() {
  pacingAccMs = FRAME_MS;
  pacingLastTs = 0;
  pacingArmed = false;
}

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
// DS touchscreen: map canvas bottom screen (256x192) to TSC 12-bit ADC
// coordinates (x 0..4095, y 0..3071), matching dust-core's frontend mapping.
function resetTouchInput() {
  touchDown = false;
  touchX = 0;
  touchY = 0;
  activePointerId = null;
  mouseDown = false;
  activeTouchId = null;
}

function updateTouchFromClient(clientX, clientY, clampToBottom) {
  if (!activeConsole || activeConsole.kind !== 0) return false;
  const rect = canvas.getBoundingClientRect();
  if (!rect || rect.width <= 0 || rect.height <= 0) return false;
  const w = canvas.width;
  const h = canvas.height;
  const mid = h / 2;
  let px = ((clientX - rect.left) * w) / rect.width;
  let py = ((clientY - rect.top) * h) / rect.height;
  if (clampToBottom) {
    px = Math.min(Math.max(px, 0), w - 1);
    py = Math.min(Math.max(py, mid), h - 1);
  } else if (px < 0 || py < mid || px >= w || py >= h) {
    return false;
  }
  touchDown = true;
  touchX = Math.min(Math.max(Math.floor((px * 4096) / w), 0), 4095);
  touchY = Math.min(Math.max(Math.floor(((py - mid) * 3072) / mid), 0), 3071);
  return true;
}

function onPointerDown(e) {
  if (activePointerId !== null) return;
  if (e.pointerType === "mouse" && e.button !== 0) return;
  if (!updateTouchFromClient(e.clientX, e.clientY, false)) return;
  activePointerId = e.pointerId;
  if (canvas.setPointerCapture) {
    try {
      canvas.setPointerCapture(e.pointerId);
    } catch {}
  }
  if (e.preventDefault) e.preventDefault();
}

function onPointerMove(e) {
  if (e.pointerId !== activePointerId) return;
  updateTouchFromClient(e.clientX, e.clientY, true);
  if (e.preventDefault) e.preventDefault();
}

function onPointerUp(e) {
  if (e.pointerId !== activePointerId) return;
  resetTouchInput();
  if (e.preventDefault) e.preventDefault();
}

function onMouseDown(e) {
  if (e.button !== 0) return;
  if (!updateTouchFromClient(e.clientX, e.clientY, false)) return;
  mouseDown = true;
  if (e.preventDefault) e.preventDefault();
}

function onMouseMove(e) {
  if (!mouseDown) return;
  updateTouchFromClient(e.clientX, e.clientY, true);
  if (e.preventDefault) e.preventDefault();
}

function onMouseUp(e) {
  if (!mouseDown) return;
  resetTouchInput();
  if (e.preventDefault) e.preventDefault();
}

function onTouchStart(e) {
  if (activeTouchId !== null) {
    if (e.preventDefault) e.preventDefault();
    return;
  }
  const t = e.changedTouches && e.changedTouches[0];
  if (!t) return;
  if (!updateTouchFromClient(t.clientX, t.clientY, false)) return;
  activeTouchId = t.identifier;
  if (e.preventDefault) e.preventDefault();
}

function onTouchMove(e) {
  if (activeTouchId === null) return;
  const list = e.changedTouches || [];
  for (let i = 0; i < list.length; i++) {
    if (list[i].identifier !== activeTouchId) continue;
    updateTouchFromClient(list[i].clientX, list[i].clientY, true);
    if (e.preventDefault) e.preventDefault();
    break;
  }
}

function onTouchEnd(e) {
  if (activeTouchId === null) return;
  const list = e.changedTouches || [];
  for (let i = 0; i < list.length; i++) {
    if (list[i].identifier !== activeTouchId) continue;
    resetTouchInput();
    if (e.preventDefault) e.preventDefault();
    break;
  }
}

if (typeof window.PointerEvent !== "undefined") {
  canvas.addEventListener("pointerdown", onPointerDown);
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", onPointerUp);
  window.addEventListener("pointercancel", onPointerUp);
} else {
  canvas.addEventListener("mousedown", onMouseDown);
  window.addEventListener("mousemove", onMouseMove);
  window.addEventListener("mouseup", onMouseUp);
  canvas.addEventListener("touchstart", onTouchStart, { passive: false });
  canvas.addEventListener("touchmove", onTouchMove, { passive: false });
  canvas.addEventListener("touchend", onTouchEnd, { passive: false });
  canvas.addEventListener("touchcancel", onTouchEnd, { passive: false });
}

window.addEventListener("blur", () => {
  buttons = 0;
  resetTouchInput();
});

function setStatus(msg) {
  statusEl.textContent = msg;
}

function setCanvasSize(w, h) {
  canvas.width = w;
  canvas.height = h;
  canvas.style.aspectRatio = `${w} / ${h}`;
}

function resetTelemetry() {
  totalFrames = 0;
  fpsWindowFrames = 0;
  fpsWindowStart = performance.now();
  resetPacing();
  frameCountEl.textContent = "0";
  fpsCounterEl.textContent = "0.0";
  frameHashEl.textContent = "—";
  audioActive = false;
}

function hashFramebuffer() {
  if (!exports || !fbPtr || !fbPixels) return "—";
  const words = new Uint32Array(exports.memory.buffer, fbPtr, fbPixels);
  let h = 2166136261 >>> 0;
  for (let i = 0; i < words.length; i++) {
    h ^= words[i];
    h = Math.imul(h, 16777619) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

function updateDiagnostics() {
  if (!activeConsole) {
    audioLabelEl.textContent = "—";
    fbLabelEl.textContent = "—";
    return;
  }
  fbLabelEl.textContent = `${fbWidth}x${fbHeight} (${activeConsole.px} px)`;
  if (!audioCtx || !audioNode) {
    audioLabelEl.textContent = `${activeConsole.sampleRate} Hz (unavailable)`;
  } else {
    const mode = audioActive ? "active" : "silent";
    audioLabelEl.textContent = `${activeConsole.sampleRate}->${audioCtx.sampleRate} Hz (${mode})`;
  }
}

function configureAudio(sampleRate) {
  audioResetPending = true;
  audioActive = false;
  if (audioNode) {
    audioNode.port.postMessage({ type: "config", sampleRate });
    audioResetPending = false;
  }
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
    audioNode = new AudioWorkletNode(audioCtx, "dust-pcm-processor", {
      numberOfInputs: 0,
      numberOfOutputs: 1,
      outputChannelCount: [2],
    });
    audioNode.connect(audioCtx.destination);
  }
  if (audioResetPending || activeConsole) {
    configureAudio(activeConsole?.sampleRate ?? 32768);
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
  if (audioNode) audioNode.port.postMessage({ type: "reset" });
  audioActive = false;
  ctrStaging = null;
  activeConsole = null;
  consoleLabelEl.textContent = "—";
  updateDiagnostics();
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

function postAudio() {
  if (!audioNode || !activeConsole) {
    audioActive = false;
    return;
  }
  const want = activeConsole.audioSamples;
  const pcm = new Int16Array(want);
  const avail = Math.min(want, audLen);
  if (avail > 0) {
    const src = new Int16Array(exports.memory.buffer, audPtr, avail);
    pcm.set(src);
  }
  // Rest of pcm stays zero-filled if the core produced fewer samples.
  let any = false;
  for (let i = 0; i < want; i++) {
    if (pcm[i] !== 0) {
      any = true;
      break;
    }
  }
  audioActive = any;
  if (!any) return;
  audioNode.port.postMessage(pcm, [pcm.buffer]);
}

function loop() {
  const now = performance.now();
  if (!paused && coreHandle !== 0n) {
    if (!pacingArmed) {
      pacingArmed = true;
      pacingLastTs = now;
    } else {
      let dt = now - pacingLastTs;
      pacingLastTs = now;
      if (dt < 0) dt = 0;
      const maxCatchupMs = FRAME_MS * MAX_FRAMES_PER_RAF;
      if (dt > maxCatchupMs) dt = maxCatchupMs;
      pacingAccMs += dt;
    }

    exports.dust_wasm_set_input(
      coreHandle,
      buttons,
      0,
      0,
      0,
      0,
      touchDown ? 1 : 0,
      touchX,
      touchY
    );
    let ran = 0;
    let rc = 0;
    while (pacingAccMs >= FRAME_MS && ran < MAX_FRAMES_PER_RAF) {
      pacingAccMs -= FRAME_MS;
      rc = exports.dust_wasm_run_frame(coreHandle, fbPtr, fbPixels, audPtr, audLen);
      if (rc < 0) {
        audioActive = false;
        break;
      }
      // Each emulated frame emits its own PCM packet; silent frames skip
      // posting so the worklet drains and underruns to silence naturally.
      postAudio();
      ran += 1;
      totalFrames += 1;
      fpsWindowFrames += 1;
      if (rc !== 0) break;
    }
    // Do not let a backlog build up on slow CPUs/hidden tabs.
    if (pacingAccMs >= FRAME_MS) pacingAccMs = 0;

    if (ran > 0) {
      presentFrame();
      frameCountEl.textContent = String(totalFrames);
      const t = performance.now();
      const elapsed = t - fpsWindowStart;
      if (elapsed >= 500) {
        const fps = (fpsWindowFrames * 1000) / elapsed;
        const ratio = fps / EMU_FPS;
        fpsCounterEl.textContent = `${fps.toFixed(1)} (${ratio.toFixed(2)}x)`;
        frameHashEl.textContent = hashFramebuffer();
        fpsWindowFrames = 0;
        fpsWindowStart = t;
      }
      updateDiagnostics();
    }
    if (rc !== 0) {
      paused = true;
      pauseBtn.textContent = "Resume";
      pacingAccMs = 0;
      setStatus(rc < 0 ? `Core run_frame failed (rc=${rc})` : "Program exited (Shutdown)");
    }
  } else {
    // Paused/idle: discard wall time so resume does not burst frames.
    pacingArmed = false;
    pacingAccMs = FRAME_MS;
    pacingLastTs = now;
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
    setCanvasSize(cfg.w, cfg.h);
  }
});

romInput.addEventListener("change", async (e) => {
  const file = e.target.files?.[0];
  if (!file || !exports) return;
  await initAudio().catch(() => {});
  cancelAnimationFrame(rafId);
  resetTouchInput();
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
  audLen = cfg.audioSamples;
  setCanvasSize(fbWidth, fbHeight);
  fbPtr = exports.blood_alloc(fbPixels * 4, 16) >>> 0;
  audPtr = exports.blood_alloc(audLen * 2, 16) >>> 0;
  configureAudio(cfg.sampleRate);
  paused = false;
  pauseBtn.textContent = "Pause";
  pauseBtn.disabled = false;
  resetBtn.disabled = false;
  consoleLabelEl.textContent = cfg.label;
  resetTelemetry();
  updateDiagnostics();
  updateSaveStateButtons();
  setStatus(`Running ${file.name} (${cfg.label}, ${data.length} bytes, audio ${cfg.sampleRate} Hz)`);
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
  resetTouchInput();
  const rc = exports.dust_wasm_reset(coreHandle);
  if (audioNode) audioNode.port.postMessage({ type: "reset" });
  resetTelemetry();
  updateDiagnostics();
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
