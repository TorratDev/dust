const statusEl = document.getElementById("status");
const consoleSelect = document.getElementById("consoleSelect");
const romInput = document.getElementById("romInput");
const pauseBtn = document.getElementById("pauseBtn");
const resetBtn = document.getElementById("resetBtn");
const saveStateBtn = document.getElementById("saveStateBtn");
const loadStateBtn = document.getElementById("loadStateBtn");
const exportStateBtn = document.getElementById("exportStateBtn");
const importStateBtn = document.getElementById("importStateBtn");
const clearStateBtn = document.getElementById("clearStateBtn");
const importStateInput = document.getElementById("importStateInput");
const backupSelect = document.getElementById("backupSelect");
const importBatteryBtn = document.getElementById("importBatteryBtn");
const downloadBatteryBtn = document.getElementById("downloadBatteryBtn");
const clearBatteryBtn = document.getElementById("clearBatteryBtn");
const importBatteryInput = document.getElementById("importBatteryInput");
const batteryLabelEl = document.getElementById("batteryLabel");
const screenshotBtn = document.getElementById("screenshotBtn");
const smokeBtn = document.getElementById("smokeBtn");
const consoleLabelEl = document.getElementById("consoleLabel");
const frameCountEl = document.getElementById("frameCount");
const fpsCounterEl = document.getElementById("fpsCounter");
const rendererLabelEl = document.getElementById("rendererLabel");
const audioLabelEl = document.getElementById("audioLabel");
const fbLabelEl = document.getElementById("fbLabel");
const frameHashEl = document.getElementById("frameHash");
const canvas = document.getElementById("screen");
const touchControls = document.getElementById("touchControls");
const dropOverlay = document.getElementById("dropOverlay");
const installBtn = document.getElementById("installBtn");
const updateBtn = document.getElementById("updateBtn");

// DS frame rate is 59.826 Hz; keep emulated time aligned to real time.
const EMU_FPS = 59.82600195;
const FRAME_MS = 1000 / EMU_FPS;
const MAX_FRAMES_PER_RAF = 3;
const MAX_STATE_FILE_BYTES = 64 * 1024 * 1024;
const MAX_ROM_FILE_BYTES = 256 * 1024 * 1024;
const MAX_BATTERY_FILE_BYTES = 1024 * 1024;
const ROM_EXTENSIONS = [".nds", ".3dsx", ".nro"];

// DS Slot-1 backup kinds match dust_ds.DS_CART_BACKUP_*.
const BACKUP_KINDS = {
  0: { name: "None", size: 0 },
  1: { name: "EEPROM4K", size: 0x200 },
  2: { name: "FRAM8K", size: 0x2000 },
  3: { name: "FRAM64K", size: 0x10000 },
  4: { name: "FRAM128K", size: 0x20000 },
  5: { name: "FLASH256K", size: 0x40000 },
  6: { name: "FLASH512K", size: 0x80000 },
  7: { name: "FLASH1M", size: 0x100000 },
};
function backupKindName(kind) {
  return BACKUP_KINDS[kind]?.name ?? "Unknown";
}

const CONSOLES = {
  0: { kind: 0, label: "DS", w: 256, h: 384, px: 256 * 384, sampleRate: 32768, audioSamples: 547 * 2 },
  1: { kind: 1, label: "3DS", w: 400, h: 480, px: 400 * 240 + 320 * 240, sampleRate: 32728, audioSamples: 546 * 2 },
  2: { kind: 2, label: "Switch", w: 1280, h: 720, px: 1280 * 720, sampleRate: 48000, audioSamples: 800 * 2 },
};

// preserveDrawingBuffer keeps the last frame readable for async toBlob screenshots.
const gl = canvas.getContext("webgl2", { antialias: false, preserveDrawingBuffer: true });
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
let audioResume = null;
let audioGesture = null;
let hasSaveState = false;
let savedState = null;
let hasBattery = false;
let backupKind = 0;
let batterySize = 0;
let autoBackupKind = 0;
let currentRomName = "";
let touchControlMask = 0;
const touchControlPointers = new Map();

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

// Matches the desktop UI layout: X/Z/S/A = A/B/X/Y, Q/W = L/R, Enter = Start,
// Tab = Select (Right Shift and Space kept as aliases).
const KEY_MAP = {
  KeyX: 1 << 0,
  KeyZ: 1 << 1,
  KeyS: 1 << 2,
  KeyA: 1 << 3,
  KeyQ: 1 << 4,
  KeyW: 1 << 5,
  ArrowUp: 1 << 8,
  ArrowDown: 1 << 9,
  ArrowLeft: 1 << 10,
  ArrowRight: 1 << 11,
  Enter: 1 << 12,
  Space: 1 << 12,
  Tab: 1 << 13,
  ShiftRight: 1 << 13,
};

window.addEventListener("keydown", (e) => {
  const mask = KEY_MAP[e.code];
  if (mask) {
    if (e.code.startsWith("Arrow") || e.code === "Tab" || e.code === "Space") e.preventDefault();
    buttons |= mask;
  }
});
window.addEventListener("keyup", (e) => {
  const mask = KEY_MAP[e.code];
  if (mask) buttons &= ~mask;
});

const GAMEPAD_DEADZONE = 0.25;
function axisToI16(value) {
  if (typeof value !== "number" || !Number.isFinite(value)) return 0;
  const clamped = Math.min(Math.max(value, -1), 1);
  if (Math.abs(clamped) < GAMEPAD_DEADZONE) return 0;
  const sign = clamped < 0 ? -1 : 1;
  const scaled = (Math.abs(clamped) - GAMEPAD_DEADZONE) / (1 - GAMEPAD_DEADZONE);
  return Math.max(-32768, Math.min(32767, Math.round(sign * scaled * 32768)));
}

function pollGamepad(stickAsDpad) {
  let mask = 0;
  let lx = 0;
  let ly = 0;
  let rx = 0;
  let ry = 0;
  if (typeof navigator === "undefined" || typeof navigator.getGamepads !== "function") {
    return { mask, lx, ly, rx, ry };
  }
  let pads;
  try {
    pads = navigator.getGamepads();
  } catch {
    return { mask, lx, ly, rx, ry };
  }
  if (!pads) return { mask, lx, ly, rx, ry };
  for (const pad of pads) {
    if (!pad || pad.connected === false) continue;
    const b = pad.buttons || [];
    const pressed = (i) => !!b[i] && (b[i].pressed || (b[i].value ?? 0) > 0.5);
    if (pressed(0)) mask |= 1 << 0;
    if (pressed(1)) mask |= 1 << 1;
    if (pressed(2)) mask |= 1 << 2;
    if (pressed(3)) mask |= 1 << 3;
    if (pressed(4) || pressed(6)) mask |= 1 << 4;
    if (pressed(5) || pressed(7)) mask |= 1 << 5;
    if (pressed(12)) mask |= 1 << 8;
    if (pressed(13)) mask |= 1 << 9;
    if (pressed(14)) mask |= 1 << 10;
    if (pressed(15)) mask |= 1 << 11;
    if (pressed(9)) mask |= 1 << 12;
    if (pressed(8)) mask |= 1 << 13;
    const axes = pad.axes || [];
    lx = axisToI16(axes[0]);
    ly = axisToI16(axes[1]);
    rx = axisToI16(axes[2]);
    ry = axisToI16(axes[3]);
    if (stickAsDpad) {
      if (lx > 16384) mask |= 1 << 11;
      else if (lx < -16384) mask |= 1 << 10;
      if (ly > 16384) mask |= 1 << 9;
      else if (ly < -16384) mask |= 1 << 8;
    }
    break;
  }
  return { mask, lx, ly, rx, ry };
}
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

function refreshTouchControls() {
  let mask = 0;
  for (const m of touchControlPointers.values()) mask |= m;
  touchControlMask = mask;
}

function touchControlBitFromEvent(e) {
  const target = e.target;
  if (!target || typeof target.closest !== "function") return 0;
  const btn = target.closest("button[data-bit]");
  if (!btn) return 0;
  const bit = Number(btn.getAttribute ? btn.getAttribute("data-bit") : NaN);
  return Number.isInteger(bit) && bit >= 0 && bit < 32 ? (1 << bit) & 0xffffffff : 0;
}

if (touchControls && typeof window.PointerEvent !== "undefined") {
  touchControls.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    const mask = touchControlBitFromEvent(e);
    if (!mask) return;
    touchControlPointers.set(e.pointerId, mask);
    refreshTouchControls();
    const btn = e.target.closest("button[data-bit]");
    if (btn && btn.setPointerCapture) {
      try {
        btn.setPointerCapture(e.pointerId);
      } catch {}
    }
    if (e.preventDefault) e.preventDefault();
  });
  const releaseTouchControl = (e) => {
    if (!touchControlPointers.has(e.pointerId)) return;
    touchControlPointers.delete(e.pointerId);
    refreshTouchControls();
  };
  touchControls.addEventListener("pointerup", releaseTouchControl);
  touchControls.addEventListener("pointercancel", releaseTouchControl);
  touchControls.addEventListener("lostpointercapture", releaseTouchControl);
}

window.addEventListener("blur", () => {
  buttons = 0;
  touchControlPointers.clear();
  refreshTouchControls();
  resetTouchInput();
});

function setStatus(msg) {
  statusEl.textContent = msg;
}

function saveFileStem(romName) {
  const base = String(romName || "rom").split(/[\\/]/).pop() || "rom";
  const stem = base.replace(/\.[^.]+$/, "");
  return stem.replace(/[^A-Za-z0-9._-]+/g, "_").replace(/^_+|_+$/g, "") || "rom";
}

function stateFilename(romName, timestamp = Date.now()) {
  return `dust-${saveFileStem(romName)}-${timestamp}.dstate`;
}

function batteryFilename(romName, timestamp = Date.now()) {
  return `dust-${saveFileStem(romName)}-${timestamp}.sav`;
}

function screenshotFilename(romName, timestamp = Date.now()) {
  return `dust-${saveFileStem(romName)}-${timestamp}.png`;
}

async function captureScreenshot(canvasEl, getRomName, timestamp = Date.now()) {
  if (!canvasEl) throw new Error("Canvas unavailable");
  const romName = typeof getRomName === "function" ? getRomName() : getRomName;
  const filename = screenshotFilename(romName, timestamp);
  if (typeof canvasEl.toBlob === "function") {
    const blob = await new Promise((resolve, reject) => {
      try {
        canvasEl.toBlob((b) => {
          if (!b) reject(new Error("Screenshot capture failed (empty PNG)"));
          else resolve(b);
        }, "image/png");
      } catch (err) {
        reject(err);
      }
    });
    return { filename, blob };
  }
  if (typeof canvasEl.toDataURL === "function") {
    const dataUrl = canvasEl.toDataURL("image/png");
    if (typeof dataUrl !== "string" || !dataUrl.startsWith("data:image/png")) {
      throw new Error("Screenshot capture failed (unsupported canvas format)");
    }
    return { filename, dataUrl };
  }
  throw new Error("Browser screenshot APIs unavailable (canvas.toBlob/toDataURL)");
}

function exportStateBlob(state) {
  const bytes = state && state.bytes ? state.bytes : state;
  if (!bytes || !bytes.length) throw new Error("No saved state to export");
  if (typeof Blob === "undefined") throw new Error("Browser Blob API unavailable");
  return new Blob([bytes], { type: "application/octet-stream" });
}

function classifyDroppedFile(name, size) {
  const rawName = typeof name === "string" ? name : "";
  const lower = rawName.toLowerCase();
  const ext = lower.includes(".") ? lower.slice(lower.lastIndexOf(".")) : "";
  const hasSize = typeof size === "number" && Number.isFinite(size);
  if (ext === ".dstate") {
    if (hasSize && size === 0) {
      return { ok: false, kind: "state", error: "State file is empty" };
    }
    if (hasSize && size > MAX_STATE_FILE_BYTES) {
      return {
        ok: false,
        kind: "state",
        error: `State file too large (${size} bytes, max ${MAX_STATE_FILE_BYTES})`,
      };
    }
    return { ok: true, kind: "state" };
  }
  if (ext === ".sav") {
    if (hasSize && size === 0) {
      return { ok: false, kind: "battery", error: "Battery file is empty" };
    }
    if (hasSize && size > MAX_BATTERY_FILE_BYTES) {
      return {
        ok: false,
        kind: "battery",
        error: `Battery file too large (${size} bytes, max ${MAX_BATTERY_FILE_BYTES})`,
      };
    }
    return { ok: true, kind: "battery" };
  }
  if (ROM_EXTENSIONS.includes(ext)) {
    if (hasSize && size === 0) {
      return { ok: false, kind: "rom", error: "ROM file is empty" };
    }
    if (hasSize && size > MAX_ROM_FILE_BYTES) {
      return {
        ok: false,
        kind: "rom",
        error: `ROM file too large (${size} bytes, max ${MAX_ROM_FILE_BYTES})`,
      };
    }
    return { ok: true, kind: "rom" };
  }
  return {
    ok: false,
    kind: "unsupported",
    error: `Unsupported file type: ${rawName || "(unnamed)"}`,
  };
}

let dragDepth = 0;

function setDropOverlayVisible(visible) {
  if (!dropOverlay) return;
  if (dropOverlay.classList && typeof dropOverlay.classList.toggle === "function") {
    dropOverlay.classList.toggle("visible", !!visible);
  }
  if (typeof dropOverlay.setAttribute === "function") {
    dropOverlay.setAttribute("aria-hidden", visible ? "false" : "true");
  }
}
setDropOverlayVisible(false);

function isFileDrag(e) {
  const dt = e && e.dataTransfer;
  if (!dt) return false;
  const types = dt.types;
  if (types) {
    if (typeof types.includes === "function" && types.includes("Files")) return true;
    if (typeof types.indexOf === "function" && types.indexOf("Files") !== -1) return true;
    for (let i = 0; i < types.length; i++) {
      if (types[i] === "Files") return true;
    }
  }
  return !!(dt.files && typeof dt.files.length === "number" && dt.files.length > 0);
}

function preventDefault(e) {
  if (e && typeof e.preventDefault === "function") e.preventDefault();
}

async function handleDroppedFiles(e) {
  const files = e && e.dataTransfer && e.dataTransfer.files;
  if (!files || typeof files.length !== "number" || files.length === 0) {
    setStatus("Drop error: no file found");
    return false;
  }
  if (files.length !== 1) {
    setStatus(`Drop error: expected exactly one file, got ${files.length}`);
    return false;
  }
  const file = files[0];
  const classified = classifyDroppedFile(file && file.name, file && file.size);
  if (!classified.ok) {
    setStatus(`Drop error: ${classified.error}`);
    return false;
  }
  if (classified.kind === "state") {
    return await importStateFromFile(file);
  }
  if (classified.kind === "battery") {
    return await importBatteryFromFile(file);
  }
  return await loadRomFile(file);
}

window.addEventListener("dragenter", (e) => {
  preventDefault(e);
  if (!isFileDrag(e)) return;
  dragDepth += 1;
  setDropOverlayVisible(true);
});
window.addEventListener("dragover", (e) => {
  preventDefault(e);
  if (!isFileDrag(e)) return;
  const dt = e.dataTransfer;
  if (dt) {
    try {
      dt.dropEffect = "copy";
    } catch {}
  }
  setDropOverlayVisible(true);
});
window.addEventListener("dragleave", () => {
  if (dragDepth > 0) dragDepth -= 1;
  if (dragDepth === 0) setDropOverlayVisible(false);
});
window.addEventListener("drop", async (e) => {
  preventDefault(e);
  dragDepth = 0;
  setDropOverlayVisible(false);
  await handleDroppedFiles(e);
});

async function readBytesFile(file, label, maxBytes) {
  if (!file) throw new Error(`No ${label.toLowerCase()} file selected`);
  if (typeof file.size === "number") {
    if (file.size === 0) throw new Error(`${label} file is empty`);
    if (file.size > maxBytes) {
      throw new Error(`${label} file too large (${file.size} bytes, max ${maxBytes})`);
    }
  }
  let buffer;
  if (typeof file.arrayBuffer === "function") {
    buffer = await file.arrayBuffer();
  } else if (typeof FileReader !== "undefined") {
    buffer = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = () => reject(reader.error ?? new Error("FileReader failed"));
      reader.readAsArrayBuffer(file);
    });
  } else {
    throw new Error(
      `Browser cannot read ${label.toLowerCase()} files (File.arrayBuffer/FileReader unavailable)`
    );
  }
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (!bytes.length) throw new Error(`${label} file is empty`);
  if (bytes.length > maxBytes) {
    throw new Error(`${label} file too large (${bytes.length} bytes, max ${maxBytes})`);
  }
  return bytes;
}

async function importStateBytes(file) {
  return await readBytesFile(file, "State", MAX_STATE_FILE_BYTES);
}

async function importBatteryBytes(file) {
  return await readBytesFile(file, "Battery", MAX_BATTERY_FILE_BYTES);
}

function downloadHref(href, filename) {
  if (typeof document === "undefined" || typeof document.createElement !== "function") {
    throw new Error("Browser download APIs unavailable (document.createElement)");
  }
  let anchor = null;
  try {
    anchor = document.createElement("a");
    anchor.href = href;
    anchor.download = filename;
    anchor.rel = "noopener";
    if (document.body && typeof document.body.appendChild === "function") {
      document.body.appendChild(anchor);
    }
    anchor.click();
  } finally {
    if (anchor && document.body && typeof document.body.removeChild === "function") {
      document.body.removeChild(anchor);
    }
  }
}

function downloadBlob(blob, filename) {
  if (
    typeof URL === "undefined" ||
    typeof URL.createObjectURL !== "function"
  ) {
    throw new Error("Browser download APIs unavailable (Blob/URL.createObjectURL)");
  }
  const url = URL.createObjectURL(blob);
  try {
    downloadHref(url, filename);
  } finally {
    if (typeof URL.revokeObjectURL === "function") {
      setTimeout(() => URL.revokeObjectURL(url), 0);
    }
  }
}

function downloadStateFile(bytes, filename) {
  const blob = exportStateBlob(bytes);
  downloadBlob(blob, filename);
}

function setCanvasSize(w, h) {
  canvas.width = w;
  canvas.height = h;
  canvas.style.aspectRatio = `${w} / ${h}`;
  if (typeof canvas.style.setProperty === "function") {
    canvas.style.setProperty("--canvas-aspect", String(w / h));
  }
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
    for (const btn of [saveStateBtn, loadStateBtn, exportStateBtn, importStateBtn, clearStateBtn]) {
      btn.disabled = true;
      btn.title = tip;
    }
    return;
  }
  saveStateBtn.title = "Save current core state in browser memory";
  importStateBtn.title = running
    ? "Load a saved state file (.dstate/.bin) into the current core"
    : "Load a ROM first";
  const hasBytes = !!savedState && !!savedState.bytes && savedState.bytes.length > 0;
  const kindOk = hasBytes && savedState.kind === activeConsole?.kind;
  loadStateBtn.title = kindOk
    ? `Restore saved ${activeConsole?.label ?? "core"} state (${savedState.bytes.length} bytes)`
    : savedState
      ? "Saved state belongs to a different console"
      : "Save a state first";
  exportStateBtn.title = hasBytes
    ? `Download saved ${activeConsole?.label ?? "core"} state as a .dstate file`
    : "Save a state first";
  clearStateBtn.title = hasBytes ? "Clear the in-memory saved state" : "No saved state";
  saveStateBtn.disabled = !running;
  loadStateBtn.disabled = !running || !kindOk;
  importStateBtn.disabled = !running;
  exportStateBtn.disabled = !hasBytes;
  clearStateBtn.disabled = !hasBytes;
}

function updateBatteryUi() {
  const running = coreHandle !== 0n;
  const dsRunning = running && activeConsole?.kind === 0;
  const usable = dsRunning && hasBattery;
  backupSelect.disabled = !usable;
  const hasBatteryBytes = usable && batterySize > 0;
  importBatteryBtn.disabled = !hasBatteryBytes;
  downloadBatteryBtn.disabled = !hasBatteryBytes;
  clearBatteryBtn.disabled = !hasBatteryBytes;
  if (!running) backupSelect.value = "auto";
  backupSelect.title = usable
    ? "DS cartridge backup type (Auto uses the ROM game_db default)"
    : "Load a DS ROM to configure battery backup";
  importBatteryBtn.title = hasBatteryBytes
    ? `Import a ${batterySize}-byte .sav battery file into the current DS core`
    : "Load a DS ROM with a battery backup type first";
  downloadBatteryBtn.title = hasBatteryBytes
    ? `Download the current ${batterySize}-byte DS battery as a .sav file`
    : "No battery backup data to download";
  clearBatteryBtn.title = hasBatteryBytes
    ? "Reset the DS battery backup to 0xFF bytes"
    : "No battery backup data to clear";
  if (!batteryLabelEl) return;
  if (!activeConsole) {
    batteryLabelEl.textContent = "—";
  } else if (activeConsole.kind !== 0) {
    batteryLabelEl.textContent = "n/a";
  } else if (!hasBattery) {
    batteryLabelEl.textContent = "unavailable";
  } else {
    batteryLabelEl.textContent = `${backupKindName(backupKind)} (${batterySize} bytes)`;
  }
}

function refreshBatteryState() {
  if (coreHandle !== 0n && activeConsole?.kind === 0 && hasBattery && exports) {
    const kind = exports.dust_wasm_backup_kind(coreHandle);
    backupKind = kind >= 0 ? kind : 0;
    const size = Number(exports.dust_wasm_battery_size(coreHandle));
    batterySize = Number.isSafeInteger(size) && size > 0 ? size : 0;
  } else {
    backupKind = 0;
    batterySize = 0;
  }
  updateBatteryUi();
}

function exportBatteryBytes() {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) {
    throw new Error("No active DS battery backup");
  }
  const size = Number(exports.dust_wasm_battery_size(coreHandle));
  if (!Number.isSafeInteger(size) || size <= 0) {
    throw new Error("No battery save configured");
  }
  const ptr = exports.blood_alloc(size, 16) >>> 0;
  if (!ptr) throw new Error(`Could not allocate ${size} bytes`);
  try {
    const rc = exports.dust_wasm_battery_read(coreHandle, ptr, size);
    if (rc < 0) throw new Error(`Battery read failed (rc=${rc})`);
    if (rc !== size) throw new Error(`Battery read size mismatch: got ${rc}, expected ${size}`);
    return new Uint8Array(exports.memory.buffer, ptr, size).slice();
  } finally {
    exports.blood_free(ptr, size);
  }
}

function applyBatteryBytes(bytes) {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) {
    setStatus("Load a DS ROM before importing a battery save");
    return false;
  }
  const expected = Number(exports.dust_wasm_battery_size(coreHandle));
  if (!Number.isSafeInteger(expected) || expected <= 0) {
    setStatus("No battery save configured (select a backup type)");
    return false;
  }
  if (bytes.length !== expected) {
    setStatus(`Battery size mismatch: expected ${expected} bytes, got ${bytes.length}`);
    return false;
  }
  const ptr = exports.blood_alloc(bytes.length, 16) >>> 0;
  if (!ptr) {
    setStatus(`Battery write failed: could not allocate ${bytes.length} bytes`);
    return false;
  }
  try {
    new Uint8Array(exports.memory.buffer).set(bytes, ptr);
    const rc = exports.dust_wasm_battery_write(coreHandle, ptr, bytes.length);
    if (rc === 0) {
      refreshBatteryState();
      setStatus(`Loaded battery save (${bytes.length} bytes)`);
      return true;
    }
    setStatus(`Battery write failed (rc=${rc})`);
    return false;
  } catch (err) {
    setStatus(`Battery write error: ${err?.message ?? err}`);
    return false;
  } finally {
    exports.blood_free(ptr, bytes.length);
  }
}

async function importBatteryFromFile(file) {
  if (!file) return false;
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) {
    setStatus("Load a DS ROM before importing a battery save");
    return false;
  }
  try {
    const bytes = await importBatteryBytes(file);
    return applyBatteryBytes(bytes);
  } catch (err) {
    setStatus(`Import battery error: ${err?.message ?? err}`);
    return false;
  }
}

function clearAudioGestureListeners(ctx) {
  if (!audioGesture) return;
  if (ctx !== undefined && audioGesture.ctx !== ctx) return;
  audioGesture.cleanup();
  audioGesture = null;
}

function installAudioGestureListeners(ctx) {
  if (audioGesture && audioGesture.ctx === ctx) return;
  clearAudioGestureListeners();
  let pending = false;
  let pendingTimer = null;
  let attempt = 0;
  const settlePending = (token) => {
    if (token !== attempt || !pending) return;
    pending = false;
    if (pendingTimer !== null) {
      clearTimeout(pendingTimer);
      pendingTimer = null;
    }
  };
  const retry = () => {
    if (audioCtx !== ctx || ctx.state !== "suspended" || pending) return;
    pending = true;
    const token = ++attempt;
    let result;
    try {
      result = ctx.resume();
    } catch {
      settlePending(token);
      return;
    }
    // Guard against a resume() that never settles so later gestures can still retry.
    pendingTimer = setTimeout(() => {
      pendingTimer = null;
      if (token === attempt) {
        pending = false;
        attempt += 1;
      }
    }, 500);
    Promise.resolve(result)
      .then(() => {
        if (token !== attempt) return;
        settlePending(token);
        if (ctx.state === "running") clearAudioGestureListeners(ctx);
      })
      .catch(() => {
        if (token !== attempt) return;
        settlePending(token);
      });
  };
  const types = ["pointerdown", "keydown", "touchstart"];
  for (const type of types) window.addEventListener(type, retry, true);
  audioGesture = {
    ctx,
    cleanup: () => {
      if (pendingTimer !== null) clearTimeout(pendingTimer);
      pendingTimer = null;
      pending = false;
      attempt += 1;
      for (const type of types) window.removeEventListener(type, retry, true);
    },
  };
}

function resumeAudio() {
  const ctx = audioCtx;
  if (!ctx || ctx.state !== "suspended") return Promise.resolve();
  if (audioResume && audioResume.ctx === ctx) return audioResume.promise;
  if (audioGesture && audioGesture.ctx === ctx) return Promise.resolve();
  const entry = { ctx, promise: null };
  entry.promise = (async () => {
    // Autoplay policy can leave resume() pending until a user gesture; bound the wait
    // so ROM loading still completes (audio resumes if the context is later allowed).
    let timer = null;
    try {
      let resuming;
      try {
        resuming = Promise.resolve(ctx.resume()).catch(() => {});
      } catch {
        resuming = Promise.resolve();
      }
      resuming.then(() => {
        if (ctx.state === "running") clearAudioGestureListeners(ctx);
      });
      await Promise.race([
        resuming,
        new Promise((resolve) => {
          timer = setTimeout(resolve, 250);
        }),
      ]);
    } finally {
      if (timer !== null) clearTimeout(timer);
    }
    if (audioCtx === ctx && ctx.state === "suspended") {
      // Safari/Firefox require resume() inside a real user gesture; wait once for it.
      installAudioGestureListeners(ctx);
    }
  })().finally(() => {
    if (audioResume === entry) audioResume = null;
  });
  audioResume = entry;
  return entry.promise;
}

async function initAudio() {
  if (!window.AudioWorkletNode || !window.AudioContext) return;
  if (!audioCtx) {
    clearAudioGestureListeners();
    audioResume = null;
    const ctx = new AudioContext({ sampleRate: 48000 });
    audioCtx = ctx;
    try {
      await ctx.audioWorklet.addModule("./audio-worklet.js");
      const node = new AudioWorkletNode(ctx, "dust-pcm-processor", {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [2],
      });
      node.connect(ctx.destination);
      audioNode = node;
    } catch (err) {
      // Allow a later initAudio() call to retry instead of leaving a broken context.
      if (audioCtx === ctx) {
        clearAudioGestureListeners(ctx);
        audioCtx = null;
      }
      if (audioResume && audioResume.ctx === ctx) audioResume = null;
      audioNode = null;
      try {
        ctx.close()?.catch(() => {});
      } catch {}
      throw err;
    }
  }
  if (audioResetPending || activeConsole) {
    configureAudio(activeConsole?.sampleRate ?? 32768);
  }
  if (audioCtx.state === "suspended") {
    await resumeAudio();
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
  savedState = null;
  backupKind = 0;
  batterySize = 0;
  autoBackupKind = 0;
  currentRomName = "";
  consoleLabelEl.textContent = "—";
  screenshotBtn.disabled = true;
  updateDiagnostics();
  updateSaveStateButtons();
  updateBatteryUi();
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

    const pad = pollGamepad(activeConsole?.kind === 0);
    exports.dust_wasm_set_input(
      coreHandle,
      buttons | touchControlMask | pad.mask,
      pad.lx,
      pad.ly,
      pad.rx,
      pad.ry,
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
  hasBattery =
    typeof exports.dust_wasm_set_backup === "function" &&
    typeof exports.dust_wasm_backup_kind === "function" &&
    typeof exports.dust_wasm_battery_size === "function" &&
    typeof exports.dust_wasm_battery_read === "function" &&
    typeof exports.dust_wasm_battery_write === "function" &&
    typeof exports.blood_alloc === "function" &&
    typeof exports.blood_free === "function";

  smokeBtn.disabled = false;
  updateSaveStateButtons();
  updateBatteryUi();
  const stateNote = hasSaveState ? "savestates enabled" : "savestates unavailable in this build";
  const batteryNote = hasBattery ? "battery saves enabled" : "battery saves unavailable";
  setStatus(
    `Ready (0 imports, no COOP/COEP required, ${stateNote}, ${batteryNote}). Load a ROM or run self-test.`
  );
}

consoleSelect.addEventListener("change", () => {
  if (coreHandle === 0n) {
    const val = consoleSelect.value;
    const cfg = val === "auto" ? CONSOLES[0] : (CONSOLES[Number(val)] ?? CONSOLES[0]);
    setCanvasSize(cfg.w, cfg.h);
  }
});

async function loadRomFile(file) {
  if (!exports) {
    setStatus("WASM not ready");
    return false;
  }
  if (!file) {
    setStatus("Load ROM error: no file selected");
    return false;
  }
  if (typeof file.size === "number") {
    if (file.size === 0) {
      setStatus("Load ROM error: ROM file is empty");
      return false;
    }
    if (file.size > MAX_ROM_FILE_BYTES) {
      setStatus(`Load ROM error: ROM file too large (${file.size} bytes, max ${MAX_ROM_FILE_BYTES})`);
      return false;
    }
  }
  let data;
  try {
    if (typeof file.arrayBuffer !== "function") {
      throw new Error("Browser cannot read ROM files");
    }
    data = new Uint8Array(await file.arrayBuffer());
  } catch (err) {
    setStatus(`Load ROM error: ${err?.message ?? err}`);
    return false;
  }
  if (!data.length) {
    setStatus("Load ROM error: ROM file is empty");
    return false;
  }
  if (data.length > MAX_ROM_FILE_BYTES) {
    setStatus(`Load ROM error: ROM file too large (${data.length} bytes, max ${MAX_ROM_FILE_BYTES})`);
    return false;
  }
  await initAudio().catch(() => {});
  cancelAnimationFrame(rafId);
  resetTouchInput();
  freeCore();
  const cfg = resolveConsole(file.name);
  const romPtr = exports.blood_alloc(data.length, 16) >>> 0;
  if (!romPtr) {
    setStatus(`Failed to load ${file.name} as ${cfg.label}`);
    pauseBtn.disabled = true;
    resetBtn.disabled = true;
    updateSaveStateButtons();
    return false;
  }
  new Uint8Array(exports.memory.buffer).set(data, romPtr);
  coreHandle = exports.dust_wasm_create(cfg.kind, romPtr, data.length);
  exports.blood_free(romPtr, data.length);
  if (coreHandle === 0n) {
    setStatus(`Failed to load ${file.name} as ${cfg.label}`);
    pauseBtn.disabled = true;
    resetBtn.disabled = true;
    updateSaveStateButtons();
    return false;
  }
  activeConsole = cfg;
  currentRomName = file.name;
  if (hasBattery && cfg.kind === 0) {
    const detectedKind = exports.dust_wasm_backup_kind(coreHandle);
    autoBackupKind = detectedKind >= 0 ? detectedKind : 0;
  } else {
    autoBackupKind = 0;
  }
  backupSelect.value = "auto";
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
  screenshotBtn.disabled = !canvas;
  consoleLabelEl.textContent = cfg.label;
  resetTelemetry();
  updateDiagnostics();
  updateSaveStateButtons();
  refreshBatteryState();
  setStatus(`Running ${file.name} (${cfg.label}, ${data.length} bytes, audio ${cfg.sampleRate} Hz)`);
  rafId = requestAnimationFrame(loop);
  return true;
}

romInput.addEventListener("change", async (e) => {
  const input = e.target;
  const file = input?.files?.[0] ?? null;
  if (input) input.value = "";
  if (!file) return;
  await loadRomFile(file);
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
  backupSelect.value = "auto";
  refreshBatteryState();
  updateDiagnostics();
  updateSaveStateButtons();
  setStatus(rc === 0 ? `Reset ${activeConsole?.label ?? "core"}` : `Reset failed (rc=${rc})`);
});

saveStateBtn.addEventListener("click", () => {
  if (coreHandle === 0n || !hasSaveState || !exports) return;
  const neededPtr = exports.blood_alloc(8, 8) >>> 0;
  if (!neededPtr) {
    setStatus("Save state failed: out of memory");
    return;
  }
  try {
    const dv = new DataView(exports.memory.buffer);
    dv.setBigUint64(neededPtr, 0n, true);
    const rc1 = exports.dust_wasm_save_state(coreHandle, 0, 0, neededPtr, 1);
    const needed = Number(new DataView(exports.memory.buffer).getBigUint64(neededPtr, true));
    if (rc1 !== -2 || !Number.isSafeInteger(needed) || needed <= 0) {
      setStatus(`Save state failed (rc=${rc1}, size=${needed})`);
      return;
    }
    const bufPtr = exports.blood_alloc(needed, 16) >>> 0;
    if (!bufPtr) {
      setStatus(`Save state failed: could not allocate ${needed} bytes`);
      return;
    }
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
  } catch (err) {
    setStatus(`Save state error: ${err?.message ?? err}`);
  } finally {
    exports.blood_free(neededPtr, 8);
  }
});

function applyStateBytes(bytes) {
  if (coreHandle === 0n || !hasSaveState || !exports) return false;
  const len = bytes.length;
  if (!len) {
    setStatus("Saved state is empty");
    return false;
  }
  const bufPtr = exports.blood_alloc(len, 16) >>> 0;
  if (!bufPtr) {
    setStatus(`Load state failed: could not allocate ${len} bytes`);
    return false;
  }
  try {
    new Uint8Array(exports.memory.buffer).set(bytes, bufPtr);
    const rc = exports.dust_wasm_load_state(coreHandle, bufPtr, len);
    if (rc === 0) {
      resetTouchInput();
      resetPacing();
      if (audioNode) audioNode.port.postMessage({ type: "reset" });
      setStatus(`Loaded ${activeConsole?.label ?? "core"} state (${len} bytes)`);
      return true;
    }
    setStatus(`Load state failed (rc=${rc})`);
    return false;
  } catch (err) {
    setStatus(`Load state error: ${err?.message ?? err}`);
    return false;
  } finally {
    exports.blood_free(bufPtr, len);
  }
}

loadStateBtn.addEventListener("click", () => {
  if (coreHandle === 0n || !hasSaveState || !exports || !savedState) return;
  if (savedState.kind !== activeConsole?.kind) {
    updateSaveStateButtons();
    setStatus("Saved state belongs to a different console");
    return;
  }
  applyStateBytes(savedState.bytes);
});

exportStateBtn.addEventListener("click", () => {
  if (!savedState || !savedState.bytes || !savedState.bytes.length) {
    setStatus("No saved state to export");
    return;
  }
  try {
    const filename = stateFilename(currentRomName);
    downloadStateFile(savedState.bytes, filename);
    setStatus(
      `Exported ${activeConsole?.label ?? "core"} state (${savedState.bytes.length} bytes) to ${filename}`
    );
  } catch (err) {
    setStatus(`Export state error: ${err?.message ?? err}`);
  }
});

importStateBtn.addEventListener("click", () => {
  if (coreHandle === 0n || !hasSaveState) return;
  if (!importStateInput || typeof importStateInput.click !== "function") {
    setStatus("Import state error: file picker unavailable");
    return;
  }
  importStateInput.click();
});

async function importStateFromFile(file) {
  if (!file) return false;
  if (coreHandle === 0n || !hasSaveState || !exports) {
    setStatus("Load a ROM before importing a state");
    return false;
  }
  try {
    const bytes = await importStateBytes(file);
    if (applyStateBytes(bytes)) {
      savedState = { kind: activeConsole?.kind, bytes };
      updateSaveStateButtons();
      return true;
    }
  } catch (err) {
    setStatus(`Import state error: ${err?.message ?? err}`);
  }
  return false;
}

importStateInput.addEventListener("change", async (e) => {
  const input = e.target;
  const file = input?.files?.[0] ?? null;
  if (input) input.value = "";
  if (!file) return;
  await importStateFromFile(file);
});

clearStateBtn.addEventListener("click", () => {
  if (!savedState) return;
  savedState = null;
  updateSaveStateButtons();
  setStatus("Cleared saved state");
});

backupSelect.addEventListener("change", () => {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) return;
  const raw = backupSelect.value;
  if (raw === "auto") {
    if (autoBackupKind !== backupKind) {
      const rc = exports.dust_wasm_set_backup(coreHandle, autoBackupKind);
      if (rc !== 0) {
        refreshBatteryState();
        setStatus(`Set battery backup failed (rc=${rc})`);
        return;
      }
    }
    refreshBatteryState();
    setStatus(`Battery backup: ${backupKindName(backupKind)} (${batterySize} bytes, auto)`);
    return;
  }
  const kind = Number(raw);
  if (!Number.isInteger(kind) || kind < 0 || kind > 7) {
    refreshBatteryState();
    return;
  }
  if (kind === backupKind) {
    refreshBatteryState();
    setStatus(`Battery backup is already ${backupKindName(kind)} (${batterySize} bytes)`);
    return;
  }
  const rc = exports.dust_wasm_set_backup(coreHandle, kind);
  if (rc !== 0) {
    refreshBatteryState();
    setStatus(`Set battery backup failed (rc=${rc})`);
    return;
  }
  refreshBatteryState();
  setStatus(`Battery backup set to ${backupKindName(backupKind)} (${batterySize} bytes)`);
});

importBatteryBtn.addEventListener("click", () => {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery) return;
  if (!importBatteryInput || typeof importBatteryInput.click !== "function") {
    setStatus("Import battery error: file picker unavailable");
    return;
  }
  importBatteryInput.click();
});

importBatteryInput.addEventListener("change", async (e) => {
  const input = e.target;
  const file = input?.files?.[0] ?? null;
  if (input) input.value = "";
  if (!file) return;
  await importBatteryFromFile(file);
});

downloadBatteryBtn.addEventListener("click", () => {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) return;
  try {
    const bytes = exportBatteryBytes();
    const filename = batteryFilename(currentRomName);
    downloadStateFile(bytes, filename);
    setStatus(`Exported DS battery (${bytes.length} bytes) to ${filename}`);
  } catch (err) {
    setStatus(`Export battery error: ${err?.message ?? err}`);
  }
});

clearBatteryBtn.addEventListener("click", () => {
  if (coreHandle === 0n || activeConsole?.kind !== 0 || !hasBattery || !exports) return;
  if (batterySize <= 0) return;
  const rc = exports.dust_wasm_set_backup(coreHandle, backupKind);
  refreshBatteryState();
  setStatus(
    rc === 0 ? `Cleared DS battery (${batterySize} bytes)` : `Clear battery failed (rc=${rc})`
  );
});

screenshotBtn.addEventListener("click", async () => {
  if (coreHandle === 0n || !canvas) return;
  try {
    const shot = await captureScreenshot(canvas, () => currentRomName);
    if (shot.blob) downloadBlob(shot.blob, shot.filename);
    else downloadHref(shot.dataUrl, shot.filename);
    setStatus(`Saved screenshot to ${shot.filename}`);
  } catch (err) {
    setStatus(`Screenshot error: ${err?.message ?? err}`);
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

function setupInstallPrompt({ win, installBtn, setStatus } = {}) {
  if (!win || typeof win.addEventListener !== "function") return false;
  let deferredPrompt = null;
  const setVisible = (visible) => {
    if (installBtn) installBtn.hidden = !visible;
  };
  const onBeforeInstall = (event) => {
    if (event && typeof event.preventDefault === "function") event.preventDefault();
    deferredPrompt = event;
    setVisible(true);
  };
  const onAppInstalled = () => {
    deferredPrompt = null;
    setVisible(false);
    if (typeof setStatus === "function") setStatus("App installed");
  };
  const onClick = async () => {
    const prompt = deferredPrompt;
    if (!prompt || typeof prompt.prompt !== "function") return false;
    deferredPrompt = null;
    setVisible(false);
    try {
      await prompt.prompt();
      const choice = prompt.userChoice ? await prompt.userChoice : null;
      const accepted = choice?.outcome === "accepted";
      if (typeof setStatus === "function") {
        setStatus(
          choice
            ? accepted
              ? "App installed"
              : "Install dismissed"
            : "Install prompt closed"
        );
      }
      return accepted;
    } catch (err) {
      if (typeof setStatus === "function") setStatus(`Install failed: ${err?.message ?? err}`);
      return false;
    }
  };
  win.addEventListener("beforeinstallprompt", onBeforeInstall);
  win.addEventListener("appinstalled", onAppInstalled);
  if (installBtn && typeof installBtn.addEventListener === "function") {
    installBtn.addEventListener("click", onClick);
  }
  return true;
}

function setupSwUpdate({ sw, registration, updateBtn, setStatus, reload } = {}) {
  if (!sw || !registration) return false;
  let waitingWorker = registration.waiting || null;
  let hadController = !!sw.controller;
  let reloaded = false;
  const notify = (msg) => {
    if (typeof setStatus === "function") setStatus(msg);
  };
  const showUpdate = (worker) => {
    if (worker) waitingWorker = worker;
    if (updateBtn) updateBtn.hidden = false;
    notify("Update available");
  };
  const onControllerChange = () => {
    // The first controllerchange is clients.claim() on a fresh install; only reload for updates.
    if (!hadController) {
      hadController = true;
      return;
    }
    if (reloaded) return;
    reloaded = true;
    let doReload = typeof reload === "function" ? reload : null;
    if (!doReload && typeof location !== "undefined" && location && typeof location.reload === "function") {
      doReload = () => location.reload();
    } else if (
      !doReload &&
      typeof window !== "undefined" &&
      window.location &&
      typeof window.location.reload === "function"
    ) {
      doReload = () => window.location.reload();
    }
    if (doReload) doReload();
    else notify("Update ready; reload the page to use it");
  };
  const trackInstalling = (worker) => {
    if (!worker || typeof worker.addEventListener !== "function") return;
    const onStateChange = () => {
      if (worker.state === "installed" && sw.controller) showUpdate(worker);
    };
    worker.addEventListener("statechange", onStateChange);
    onStateChange();
  };
  if (typeof registration.addEventListener === "function") {
    registration.addEventListener("updatefound", () => trackInstalling(registration.installing));
  }
  if (typeof sw.addEventListener === "function") {
    sw.addEventListener("controllerchange", onControllerChange);
  }
  if (registration.installing) trackInstalling(registration.installing);
  if (registration.waiting && sw.controller) showUpdate(registration.waiting);
  if (updateBtn && typeof updateBtn.addEventListener === "function") {
    updateBtn.addEventListener("click", () => {
      const worker = waitingWorker || registration.waiting;
      if (!worker || typeof worker.postMessage !== "function") return;
      worker.postMessage({ type: "SKIP_WAITING" });
      notify("Updating app...");
    });
  }
  return true;
}

setupInstallPrompt({ win: window, installBtn, setStatus });

if (
  typeof navigator !== "undefined" &&
  navigator.serviceWorker &&
  typeof navigator.serviceWorker.register === "function" &&
  typeof location !== "undefined" &&
  location.protocol.startsWith("http")
) {
  try {
    navigator.serviceWorker
      .register("./sw.js")
      .then((reg) => {
        setupSwUpdate({
          sw: navigator.serviceWorker,
          registration: reg,
          updateBtn,
          setStatus,
        });
      })
      .catch(() => {});
  } catch {}
}

boot().catch((err) => {
  setStatus(`Load error: ${err.message}`);
});
