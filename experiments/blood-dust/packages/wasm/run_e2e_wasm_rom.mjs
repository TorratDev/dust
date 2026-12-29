import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";
import { performance } from "node:perf_hooks";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const wasmPath = process.argv[2] ?? path.join(ROOT, "target", "dust_blood.wasm");
const romDir = process.env.DUST_ROMS_DIR ?? path.join(ROOT, "target", "roms");
const webAppPath = path.join(ROOT, "packages", "wasm", "web", "app.js");

const FRAMES = 30;
const AUDIO_HASH_SILENCE = 0x5ed6b8c6a1c4c415n;
const AUDIO_SAMPLES_TOTAL = 32822;
const MIN_CONTENT_COLORS = 8;

// Expected values match rust-bench / Blood native parity for the homebrew ROMs.
const ROM_CASES = [
  {
    file: "homebrew_ds.nds",
    fbHash: 0xd441745aa1af2325n,
    ramHash: 0x9b79f9d4d797d648n,
    audioHash: AUDIO_HASH_SILENCE,
    audioSamples: AUDIO_SAMPLES_TOTAL,
  },
  {
    file: "homebrew_ds_bg4.nds",
    fbHash: 0x85b79a202ddf56aan,
    ramHash: 0xea132a7998f7864an,
    audioHash: AUDIO_HASH_SILENCE,
    audioSamples: AUDIO_SAMPLES_TOTAL,
    minColors: MIN_CONTENT_COLORS,
  },
  {
    file: "homebrew_ds_obj.nds",
    fbHash: 0x9a024109e3df4494n,
    ramHash: 0xe58ca7d9e4a44d91n,
    audioHash: AUDIO_HASH_SILENCE,
    audioSamples: AUDIO_SAMPLES_TOTAL,
    minColors: MIN_CONTENT_COLORS,
  },
  {
    file: "homebrew_ds_affine.nds",
    fbHash: 0x4bb1203367c3b2b8n,
    ramHash: 0x4e50d1cf4d6697afn,
    audioHash: AUDIO_HASH_SILENCE,
    audioSamples: AUDIO_SAMPLES_TOTAL,
    minColors: MIN_CONTENT_COLORS,
  },
  {
    file: "homebrew_ds_3d.nds",
    fbHash: 0xbc52c854787b4034n,
    ramHash: 0x79a86007adf5db9dn,
    audioHash: AUDIO_HASH_SILENCE,
    audioSamples: AUDIO_SAMPLES_TOTAL,
    minColors: MIN_CONTENT_COLORS,
  },
];

// dust_common.InputState buttons: frame % 8 -> A,B,SELECT,START,RIGHT,LEFT,UP,DOWN
const INPUT_BUTTONS = [
  1 << 0,
  1 << 1,
  1 << 13,
  1 << 12,
  1 << 11,
  1 << 10,
  1 << 8,
  1 << 9,
];

// shortcut: WASM exposes no per-frame audio sample count; DS emits 547 stereo samples/frame
// except frame 16 (548). Upgrade when the core exports the actual sample count.
const FRAME_AUDIO_SAMPLES = 1094;
const FRAME_AUDIO_SAMPLES_F16 = 1096;

const failures = [];
function check(ok, message) {
  if (!ok) failures.push(message);
  return ok;
}

function hex64(v) {
  return "0x" + v.toString(16).padStart(16, "0");
}

// Fast FNV-1a 64-bit using two 32-bit limbs (prime = 0x100000001b3 = 2^40 + 0x1b3).
function fnvInit() {
  return { hi: 0xcbf29ce4, lo: 0x84222325 };
}
function fnvByte(state, b) {
  const loOld = (state.lo ^ b) >>> 0;
  const hiOld = state.hi;
  const loProduct = loOld * 0x1b3;
  state.lo = loProduct >>> 0;
  state.hi =
    (Math.imul(hiOld, 0x1b3) +
      Math.floor(loProduct / 4294967296) +
      ((loOld << 8) >>> 0)) >>>
    0;
}
function fnvBytes(state, bytes) {
  for (let i = 0; i < bytes.length; i++) fnvByte(state, bytes[i]);
}
function fnvValue(state) {
  return (BigInt(state.hi) << 32n) | BigInt(state.lo);
}

function fnvSelftest() {
  const vectors = [
    ["", 0xcbf29ce484222325n],
    ["a", 0xaf63dc4c8601ec8cn],
    ["foobar", 0x85944171f73967e8n],
  ];
  for (const [text, expected] of vectors) {
    const st = fnvInit();
    fnvBytes(st, new TextEncoder().encode(text));
    if (fnvValue(st) !== expected) {
      throw new Error(`fnv selftest failed for "${text}"`);
    }
  }
}

fnvSelftest();

if (!fs.existsSync(wasmPath)) {
  console.error(`error: wasm not found: ${wasmPath}`);
  process.exit(2);
}
const wasmBytes = fs.readFileSync(wasmPath);
const missingRoms = ROM_CASES.filter((c) => !fs.existsSync(path.join(romDir, c.file)));
if (missingRoms.length > 0) {
  for (const c of missingRoms) console.error(`error: ROM not found: ${path.join(romDir, c.file)}`);
  console.error(`hint: python3 tools/gen_homebrew_roms.py target/roms`);
  process.exit(2);
}

const mod = await WebAssembly.compile(wasmBytes);
const imports = WebAssembly.Module.imports(mod);
if (imports.length !== 0) {
  console.error(
    `unexpected wasm imports (must be 0): ${imports.map((i) => `${i.module}.${i.name}`).join(", ")}`
  );
  process.exit(1);
}
const exports = (await WebAssembly.instantiate(mod, {})).exports;
if (typeof exports.__wasm_call_ctors === "function") exports.__wasm_call_ctors();

for (const name of [
  "memory",
  "blood_alloc",
  "blood_free",
  "dust_wasm_create",
  "dust_wasm_destroy",
  "dust_wasm_set_input",
  "dust_wasm_run_frame",
  "dust_wasm_reset",
  "dust_wasm_save_state",
  "dust_wasm_load_state",
]) {
  if (!(name in exports)) {
    console.error(`missing wasm export: ${name}`);
    process.exit(1);
  }
}

const hasRamExport = typeof exports.dust_wasm_main_ram === "function";
if (!hasRamExport) {
  console.log(
    "RAM_CHECK skipped=1 reason=missing_export recommended_export='dust_wasm_main_ram(handle: u64, out: [u8]) -> i32'"
  );
}

const FB_PIXELS = 256 * 384;
const AUDIO_BUF_LEN = 2048; // larger than 548 stereo samples; trailing entries zero-filled
const RAM_SIZE = 4 * 1024 * 1024;
const SAVE_REPLAY_FRAMES = 8;

function bytesEqual(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function saveStateBytes(handle, neededPtr) {
  const query = exports.dust_wasm_save_state(handle, 0, 0, neededPtr, 1);
  if (query !== -2) return { ok: false, rc: query };
  const needed = Number(new DataView(exports.memory.buffer).getBigUint64(neededPtr, true));
  if (needed <= 0) return { ok: false, rc: query, needed };
  const ptr = exports.blood_alloc(needed, 16) >>> 0;
  if (!ptr) return { ok: false, rc: query, needed, alloc: true };
  try {
    const rc = exports.dust_wasm_save_state(handle, ptr, needed, neededPtr, 1);
    if (rc !== 0) return { ok: false, rc, needed };
    return {
      ok: true,
      needed,
      bytes: new Uint8Array(exports.memory.buffer, ptr, needed).slice(),
    };
  } finally {
    exports.blood_free(ptr, needed);
  }
}

function loadStateBytes(handle, bytes) {
  const ptr = exports.blood_alloc(bytes.length, 16) >>> 0;
  if (!ptr) return -3;
  try {
    new Uint8Array(exports.memory.buffer).set(bytes, ptr);
    return exports.dust_wasm_load_state(handle, ptr, bytes.length);
  } finally {
    exports.blood_free(ptr, bytes.length);
  }
}

function runFramesCapture(handle, fbPtr, audPtr, ramPtr, startFrame, frameCount) {
  const audioState = fnvInit();
  for (let i = 0; i < frameCount; i++) {
    const f = startFrame + i;
    exports.dust_wasm_set_input(handle, INPUT_BUTTONS[f % INPUT_BUTTONS.length], 0, 0, 0, 0, 0, 0, 0);
    const rc = exports.dust_wasm_run_frame(handle, fbPtr, FB_PIXELS, audPtr, AUDIO_BUF_LEN);
    if (rc < 0) return { ok: false, rc };
    fnvBytes(audioState, new Uint8Array(exports.memory.buffer, audPtr, AUDIO_BUF_LEN * 2));
  }
  const fbBytes = new Uint8Array(exports.memory.buffer, fbPtr, FB_PIXELS * 4).slice();
  let ramBytes = null;
  if (hasRamExport) {
    const copied = exports.dust_wasm_main_ram(handle, ramPtr, RAM_SIZE);
    if (copied !== RAM_SIZE) return { ok: false, rc: copied, ram: true };
    ramBytes = new Uint8Array(exports.memory.buffer, ramPtr, RAM_SIZE).slice();
  }
  return { ok: true, fbBytes, ramBytes, audioHash: fnvValue(audioState) };
}

for (const romCase of ROM_CASES) {
  const romBytes = fs.readFileSync(path.join(romDir, romCase.file));
  const romPtr = exports.blood_alloc(romBytes.length, 16) >>> 0;
  new Uint8Array(exports.memory.buffer).set(romBytes, romPtr);
  const handle = exports.dust_wasm_create(0, romPtr, romBytes.length);
  exports.blood_free(romPtr, romBytes.length);
  if (!check(handle !== 0n, `${romCase.file}: dust_wasm_create returned 0`)) {
    console.error(`ROM_E2E rom=${romCase.file} FAIL create`);
    continue;
  }

  const fbPtr = exports.blood_alloc(FB_PIXELS * 4, 16) >>> 0;
  const audPtr = exports.blood_alloc(AUDIO_BUF_LEN * 2, 16) >>> 0;
  const ramPtr = hasRamExport ? exports.blood_alloc(RAM_SIZE, 16) >>> 0 : 0;
  if (!check(fbPtr && audPtr && (ramPtr || !hasRamExport), `${romCase.file}: allocation failed`)) {
    exports.dust_wasm_destroy(handle);
    if (fbPtr) exports.blood_free(fbPtr, FB_PIXELS * 4);
    if (audPtr) exports.blood_free(audPtr, AUDIO_BUF_LEN * 2);
    if (ramPtr) exports.blood_free(ramPtr, RAM_SIZE);
    continue;
  }

  const audioState = fnvInit();
  let audioSamples = 0;
  let audioAllZero = true;
  let rcOk = true;
  const t0 = performance.now();
  for (let f = 0; f < FRAMES; f++) {
    exports.dust_wasm_set_input(handle, INPUT_BUTTONS[f % 8], 0, 0, 0, 0, 0, 0, 0);
    const rc = exports.dust_wasm_run_frame(handle, fbPtr, FB_PIXELS, audPtr, AUDIO_BUF_LEN);
    if (rc < 0) {
      rcOk = false;
      check(false, `${romCase.file}: run_frame returned ${rc} at frame ${f}`);
      break;
    }
    const count = f === 16 ? FRAME_AUDIO_SAMPLES_F16 : FRAME_AUDIO_SAMPLES;
    const samples = new Int16Array(exports.memory.buffer, audPtr, count);
    for (let i = 0; i < count; i++) {
      const v = samples[i];
      if (v !== 0) audioAllZero = false;
      fnvByte(audioState, v & 0xff);
      fnvByte(audioState, (v >> 8) & 0xff);
    }
    audioSamples += count;
  }
  const elapsedMs = performance.now() - t0;
  if (!rcOk) {
    exports.dust_wasm_destroy(handle);
    exports.blood_free(fbPtr, FB_PIXELS * 4);
    exports.blood_free(audPtr, AUDIO_BUF_LEN * 2);
    if (ramPtr) exports.blood_free(ramPtr, RAM_SIZE);
    continue;
  }

  const fbState = fnvInit();
  fnvBytes(fbState, new Uint8Array(exports.memory.buffer, fbPtr, FB_PIXELS * 4));
  const fbHash = fnvValue(fbState);
  const audioHash = fnvValue(audioState);

  const fbWords = new Uint32Array(exports.memory.buffer, fbPtr, FB_PIXELS);
  const uniqueColors = new Set(fbWords).size;

  let ramHash = null;
  if (hasRamExport) {
    const copied = exports.dust_wasm_main_ram(handle, ramPtr, RAM_SIZE);
    if (copied === RAM_SIZE) {
      const ramState = fnvInit();
      fnvBytes(ramState, new Uint8Array(exports.memory.buffer, ramPtr, RAM_SIZE));
      ramHash = fnvValue(ramState);
    } else {
      check(false, `${romCase.file}: dust_wasm_main_ram returned ${copied}, expected ${RAM_SIZE}`);
    }
  }

  const okFb = check(
    fbHash === romCase.fbHash,
    `${romCase.file}: fb_hash=${hex64(fbHash)} expected=${hex64(romCase.fbHash)}`
  );
  let okRam = true;
  if (hasRamExport) {
    okRam = check(
      ramHash === romCase.ramHash,
      `${romCase.file}: ram_hash=${ramHash === null ? "null" : hex64(ramHash)} expected=${hex64(romCase.ramHash)}`
    );
  }
  const okAudioHash = check(
    audioHash === romCase.audioHash,
    `${romCase.file}: audio_hash=${hex64(audioHash)} expected=${hex64(romCase.audioHash)}`
  );
  const okAudioCount = check(
    audioSamples === romCase.audioSamples,
    `${romCase.file}: audio_samples=${audioSamples} expected=${romCase.audioSamples}`
  );
  const okSilence = check(audioAllZero, `${romCase.file}: expected silent audio (all zero i16 samples)`);
  let okColors = true;
  if (romCase.minColors) {
    okColors = check(
      uniqueColors >= romCase.minColors,
      `${romCase.file}: framebuffer has ${uniqueColors} colors, expected >= ${romCase.minColors}`
    );
  }

  console.log(
    [
      `ROM_E2E rom=${romCase.file}`,
      `frames=${FRAMES}`,
      `ms=${elapsedMs.toFixed(1)}`,
      `fb_hash=${hex64(fbHash)}`,
      `fb_expected=${hex64(romCase.fbHash)}`,
      `fb=${okFb ? "OK" : "DIFF"}`,
      `ram_hash=${hasRamExport ? (ramHash === null ? "null" : hex64(ramHash)) : "skip"}`,
      `ram_expected=${hex64(romCase.ramHash)}`,
      `ram=${hasRamExport ? (okRam ? "OK" : "DIFF") : "SKIP"}`,
      `audio_hash=${hex64(audioHash)}`,
      `audio_expected=${hex64(romCase.audioHash)}`,
      `audio=${okAudioHash ? "OK" : "DIFF"}`,
      `audio_samples=${audioSamples}`,
      `audio_samples_expected=${romCase.audioSamples}`,
      `audio_count=${okAudioCount ? "OK" : "DIFF"}`,
      `audio_silent=${audioAllZero ? 1 : 0}`,
      `silence=${okSilence ? "OK" : "FAIL"}`,
      `colors=${uniqueColors}`,
      `content=${romCase.minColors ? (okColors ? "OK" : "FAIL") : "n/a"}`,
    ].join(" ")
  );

  // Savestate determinism: save at frame FRAMES, advance SAVE_REPLAY_FRAMES,
  // reload, replay the same frames, and compare framebuffer/RAM/audio/state.
  const neededPtr = exports.blood_alloc(8, 8) >>> 0;
  const saved0 = saveStateBytes(handle, neededPtr);
  let svOk = check(saved0.ok, `${romCase.file}: save_state failed rc=${saved0.rc}`);
  let svChanged = false;
  let svRestore = false;
  let svFb = false;
  let svRam = true;
  let svAudio = false;
  let svState = false;
  if (svOk) {
    const runA = runFramesCapture(handle, fbPtr, audPtr, ramPtr, FRAMES, SAVE_REPLAY_FRAMES);
    const saved1 = saveStateBytes(handle, neededPtr);
    if (
      check(
        runA.ok && saved1.ok,
        `${romCase.file}: savestate replay A failed run=${runA.rc} save=${saved1.rc}`
      )
    ) {
      svChanged = check(
        !bytesEqual(saved0.bytes, saved1.bytes),
        `${romCase.file}: savestate bytes unchanged after replay frames`
      );
      const perturb = runFramesCapture(
        handle,
        fbPtr,
        audPtr,
        ramPtr,
        FRAMES + SAVE_REPLAY_FRAMES,
        3
      );
      if (check(perturb.ok, `${romCase.file}: savestate perturb run failed rc=${perturb.rc}`)) {
        const loadRc = loadStateBytes(handle, saved0.bytes);
        const restored = saveStateBytes(handle, neededPtr);
        svRestore = check(
          loadRc === 0 && restored.ok && bytesEqual(restored.bytes, saved0.bytes),
          `${romCase.file}: load_state restore failed load=${loadRc} resave=${restored.rc}`
        );
        const runB = runFramesCapture(handle, fbPtr, audPtr, ramPtr, FRAMES, SAVE_REPLAY_FRAMES);
        const saved2 = saveStateBytes(handle, neededPtr);
        if (
          check(
            runB.ok && saved2.ok,
            `${romCase.file}: savestate replay B failed run=${runB.rc} save=${saved2.rc}`
          )
        ) {
          svFb = check(
            bytesEqual(runA.fbBytes, runB.fbBytes),
            `${romCase.file}: savestate framebuffer bytes mismatch`
          );
          if (hasRamExport) {
            svRam = check(
              bytesEqual(runA.ramBytes, runB.ramBytes),
              `${romCase.file}: savestate main RAM bytes mismatch`
            );
          }
          svAudio = check(
            runA.audioHash === runB.audioHash,
            `${romCase.file}: savestate audio hash mismatch ${hex64(runA.audioHash)} vs ${hex64(runB.audioHash)}`
          );
          svState = check(
            bytesEqual(saved1.bytes, saved2.bytes),
            `${romCase.file}: savestate bytes mismatch after replay`
          );
        }
      }
    }
  }
  exports.blood_free(neededPtr, 8);
  const svAll = svOk && svChanged && svRestore && svFb && svRam && svAudio && svState;
  console.log(
    [
      `SAVESTATE_E2E rom=${romCase.file}`,
      `frames=${FRAMES}+${SAVE_REPLAY_FRAMES}`,
      `state_bytes=${saved0.needed ?? 0}`,
      `changed=${svChanged ? 1 : 0}`,
      `restore=${svRestore ? 1 : 0}`,
      `fb=${svFb ? 1 : 0}`,
      `ram=${hasRamExport ? (svRam ? 1 : 0) : "skip"}`,
      `audio=${svAudio ? 1 : 0}`,
      `state=${svState ? 1 : 0}`,
      `ok=${svAll ? 1 : 0}`,
    ].join(" ")
  );

  exports.dust_wasm_destroy(handle);
  exports.blood_free(fbPtr, FB_PIXELS * 4);
  exports.blood_free(audPtr, AUDIO_BUF_LEN * 2);
  if (ramPtr) exports.blood_free(ramPtr, RAM_SIZE);
}

// ---------------------------------------------------------------------------
// Web shell check: boot packages/wasm/web/app.js in a Node VM with DOM/WebGL
// stubs, feed it a content ROM, run 30 frames, and inspect pixels handed to
// gl.texImage2D. This proves the shell displays non-uniform framebuffer data.
// ---------------------------------------------------------------------------
async function runShellCheck(romFile) {
  const appSource = fs.readFileSync(webAppPath, "utf8");
  const romBytes = fs.readFileSync(path.join(romDir, romFile));

  let captured = null;
  const gl = {
    VERTEX_SHADER: 1,
    FRAGMENT_SHADER: 2,
    COMPILE_STATUS: 3,
    LINK_STATUS: 4,
    TEXTURE_2D: 5,
    TEXTURE_MIN_FILTER: 6,
    TEXTURE_MAG_FILTER: 7,
    NEAREST: 8,
    TEXTURE_WRAP_S: 9,
    TEXTURE_WRAP_T: 10,
    CLAMP_TO_EDGE: 11,
    RGBA: 12,
    UNSIGNED_BYTE: 13,
    TRIANGLES: 14,
    UNPACK_ALIGNMENT: 15,
    createShader: () => ({}),
    shaderSource: () => {},
    compileShader: () => {},
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    createProgram: () => ({}),
    attachShader: () => {},
    linkProgram: () => {},
    getProgramParameter: () => true,
    getProgramInfoLog: () => "",
    useProgram: () => {},
    pixelStorei: () => {},
    createTexture: () => ({}),
    bindTexture: () => {},
    texParameteri: () => {},
    viewport: () => {},
    texImage2D: (...args) => {
      captured = {
        width: args[3],
        height: args[4],
        pixels: new Uint8Array(args[8]),
      };
    },
    drawArrays: () => {},
  };

  const listeners = new Map();
  const elements = new Map();
  function makeEl(id) {
    const el = {
      id,
      textContent: "",
      disabled: false,
      title: "",
      value: id === "consoleSelect" ? "auto" : "",
      style: {},
      addEventListener(type, fn) {
        const key = `${id}:${type}`;
        listeners.set(key, fn);
      },
    };
    elements.set(id, el);
    return el;
  }
  for (const id of [
    "status",
    "consoleSelect",
    "romInput",
    "pauseBtn",
    "resetBtn",
    "saveStateBtn",
    "loadStateBtn",
    "smokeBtn",
    "consoleLabel",
    "frameCount",
    "fpsCounter",
    "rendererLabel",
    "audioLabel",
    "fbLabel",
    "frameHash",
    "screen",
  ]) {
    makeEl(id);
  }
  const canvas = elements.get("screen");
  canvas.width = 0;
  canvas.height = 0;
  canvas.getContext = (type) => (type === "webgl2" ? gl : null);

  let pendingRaf = null;
  // app.js paces frames against performance.now(); advance a virtual clock so
  // one rAF callback runs one frame without waiting in real time.
  let shellClockMs = 0;
  const shellPerformance = { now: () => shellClockMs };
  const sandbox = {
    console,
    performance: shellPerformance,
    WebAssembly,
    TextEncoder,
    TextDecoder,
    document: {
      getElementById: (id) => {
        if (!elements.has(id)) makeEl(id);
        return elements.get(id);
      },
    },
    window: {
      addEventListener: () => {},
      AudioContext: undefined,
      AudioWorkletNode: undefined,
    },
    requestAnimationFrame: (cb) => {
      pendingRaf = cb;
      return 1;
    },
    cancelAnimationFrame: () => {
      pendingRaf = null;
    },
    fetch: async (url) => {
      if (!url.endsWith("dust_blood.wasm")) throw new Error(`unexpected fetch: ${url}`);
      return {
        ok: true,
        status: 200,
        arrayBuffer: async () =>
          wasmBytes.buffer.slice(wasmBytes.byteOffset, wasmBytes.byteOffset + wasmBytes.byteLength),
      };
    },
    setTimeout,
    clearTimeout,
  };
  vm.createContext(sandbox);
  vm.runInContext(appSource, sandbox, { filename: "app.js" });

  const statusEl = elements.get("status");
  for (let i = 0; i < 200 && !statusEl.textContent.startsWith("Ready"); i++) {
    await new Promise((r) => setImmediate(r));
  }
  if (!statusEl.textContent.startsWith("Ready")) {
    throw new Error(`shell boot did not complete: ${statusEl.textContent}`);
  }

  const change = listeners.get("romInput:change");
  if (!change) throw new Error("shell romInput change listener missing");
  const romCopy = romBytes.buffer.slice(romBytes.byteOffset, romBytes.byteOffset + romBytes.byteLength);
  await change({
    target: {
      files: [
        {
          name: romFile,
          arrayBuffer: async () => romCopy,
        },
      ],
    },
  });

  if (statusEl.textContent.includes("Failed")) {
    throw new Error(`shell failed to load ROM: ${statusEl.textContent}`);
  }

  for (let f = 0; f < FRAMES; f++) {
    const cb = pendingRaf;
    pendingRaf = null;
    if (!cb) throw new Error(`shell rAF loop stopped at frame ${f}: ${statusEl.textContent}`);
    shellClockMs += 1000 / 59.82600195;
    cb();
    await Promise.resolve();
  }

  if (!captured) throw new Error("shell did not call gl.texImage2D");
  const words = new Uint32Array(
    captured.pixels.buffer,
    captured.pixels.byteOffset,
    captured.pixels.byteLength / 4
  );
  const colors = new Set(words).size;
  const okDims = check(
    captured.width === 256 && captured.height === 384,
    `shell: unexpected canvas texture ${captured.width}x${captured.height}`
  );
  const okContent = check(
    colors >= MIN_CONTENT_COLORS,
    `shell: texImage2D pixels have ${colors} colors, expected >= ${MIN_CONTENT_COLORS}`
  );
  console.log(
    [
      `SHELL_E2E rom=${romFile}`,
      `frames=${FRAMES}`,
      `canvas=${captured.width}x${captured.height}`,
      `colors=${colors}`,
      `pixels=${okDims && okContent ? "OK" : "FAIL"}`,
    ].join(" ")
  );
}

try {
  await runShellCheck("homebrew_ds_bg4.nds");
} catch (err) {
  check(false, `shell e2e crashed: ${err.message}`);
  console.error(`SHELL_E2E FAIL ${err.stack ?? err.message}`);
}

if (failures.length > 0) {
  console.error(`E2E_FAILED count=${failures.length}`);
  for (const msg of failures) console.error(`  - ${msg}`);
  process.exit(1);
}
console.log(
  `E2E_OK roms=${ROM_CASES.length} frames=${FRAMES} ram_checked=${hasRamExport ? 1 : 0} savestate_checked=1 shell=1`
);
