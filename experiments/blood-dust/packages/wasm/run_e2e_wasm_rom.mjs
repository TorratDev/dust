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

// Expected values match the frozen golden oracle (tools/golden_oracle.json) for the homebrew ROMs.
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
  "dust_wasm_set_backup",
  "dust_wasm_backup_kind",
  "dust_wasm_battery_size",
  "dust_wasm_battery_read",
  "dust_wasm_battery_write",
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

  // Battery backup ABI + savestate preservation per ROM.
  const batterySize = 512;
  const battPtr = exports.blood_alloc(batterySize, 16) >>> 0;
  const batteryPattern = new Uint8Array(batterySize);
  for (let i = 0; i < batterySize; i++) batteryPattern[i] = (i * 13 + 7) & 0xff;
  let batteryOk = check(battPtr !== 0, `${romCase.file}: battery buffer allocation failed`);
  if (batteryOk) {
    new Uint8Array(exports.memory.buffer).set(batteryPattern, battPtr);
    batteryOk =
      check(
        exports.dust_wasm_set_backup(handle, 1) === 0 &&
          exports.dust_wasm_backup_kind(handle) === 1 &&
          exports.dust_wasm_battery_size(handle) === 512n,
        `${romCase.file}: set_backup EEPROM4K failed`
      ) && batteryOk;
    batteryOk =
      check(
        exports.dust_wasm_set_backup(handle, 8) === -2 &&
          exports.dust_wasm_set_backup(0n, 1) === -1 &&
          exports.dust_wasm_battery_read(handle, battPtr, batterySize - 1) === -2 &&
          exports.dust_wasm_battery_read(0n, battPtr, batterySize) === -1 &&
          exports.dust_wasm_battery_write(handle, battPtr, batterySize - 1) === -2 &&
          exports.dust_wasm_battery_write(0n, battPtr, batterySize) === -1,
        `${romCase.file}: battery error cases failed (bad handle/size/buffer)`
      ) && batteryOk;
    const battWrite = exports.dust_wasm_battery_write(handle, battPtr, batterySize);
    const battRead = exports.dust_wasm_battery_read(handle, battPtr, batterySize);
    const battBytes = new Uint8Array(exports.memory.buffer, battPtr, batterySize).slice();
    batteryOk =
      check(
        battWrite === 0 && battRead === batterySize && bytesEqual(battBytes, batteryPattern),
        `${romCase.file}: battery pattern roundtrip failed write=${battWrite} read=${battRead}`
      ) && batteryOk;
  }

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
  let svBattery = false;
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
        let mutatedBattery = false;
        if (battPtr) {
          const patternB = new Uint8Array(batterySize).fill(0xa5);
          new Uint8Array(exports.memory.buffer).set(patternB, battPtr);
          mutatedBattery = exports.dust_wasm_battery_write(handle, battPtr, batterySize) === 0;
        }
        const loadRc = loadStateBytes(handle, saved0.bytes);
        const restored = saveStateBytes(handle, neededPtr);
        svRestore = check(
          loadRc === 0 && restored.ok && bytesEqual(restored.bytes, saved0.bytes),
          `${romCase.file}: load_state restore failed load=${loadRc} resave=${restored.rc}`
        );
        if (battPtr) {
          const battRestoreRc = exports.dust_wasm_battery_read(handle, battPtr, batterySize);
          const battRestoreBytes = new Uint8Array(exports.memory.buffer, battPtr, batterySize).slice();
          svBattery = check(
            batteryOk &&
              mutatedBattery &&
              battRestoreRc === batterySize &&
              bytesEqual(battRestoreBytes, batteryPattern),
            `${romCase.file}: savestate battery restore mismatch rc=${battRestoreRc} mutated=${mutatedBattery}`
          );
        } else {
          svBattery = check(false, `${romCase.file}: no battery buffer for savestate restore`);
        }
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
  if (battPtr) exports.blood_free(battPtr, batterySize);
  const svAll =
    svOk && svChanged && svRestore && svFb && svRam && svAudio && svState && svBattery && batteryOk;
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
      `battery=${svBattery && batteryOk ? 1 : 0}`,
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
  const windowListeners = new Map();
  const elements = new Map();
  const downloads = [];
  const revokedUrls = [];
  const createdAnchors = [];
  const bodyChildren = [];
  const swRegisterCalls = [];
  const swListeners = new Map();
  const swRegistrationListeners = new Map();
  let swReloads = 0;
  const swRegistration = {
    installing: null,
    waiting: null,
    addEventListener(type, fn) {
      const list = swRegistrationListeners.get(type) ?? [];
      list.push(fn);
      swRegistrationListeners.set(type, list);
    },
  };
  const swContainer = {
    controller: { state: "activated" },
    register: async (url) => {
      swRegisterCalls.push(url);
      return swRegistration;
    },
    addEventListener(type, fn) {
      const list = swListeners.get(type) ?? [];
      list.push(fn);
      swListeners.set(type, list);
    },
  };
  const mockURL = {
    createObjectURL(blob) {
      const url = `blob:mock-${downloads.length + 1}`;
      downloads.push({ url, blob });
      return url;
    },
    revokeObjectURL(url) {
      revokedUrls.push(url);
    },
  };
  const mockBody = {
    appendChild(el) {
      bodyChildren.push(el);
      return el;
    },
    removeChild(el) {
      const index = bodyChildren.indexOf(el);
      if (index >= 0) bodyChildren.splice(index, 1);
      return el;
    },
  };
  function makeEl(id) {
    const classes = new Set();
    const attrs = new Map();
    const el = {
      id,
      textContent: "",
      hidden: id === "installBtn" || id === "updateBtn",
      disabled: [
        "pauseBtn",
        "resetBtn",
        "saveStateBtn",
        "loadStateBtn",
        "exportStateBtn",
        "importStateBtn",
        "clearStateBtn",
        "backupSelect",
        "importBatteryBtn",
        "downloadBatteryBtn",
        "clearBatteryBtn",
        "screenshotBtn",
        "smokeBtn",
      ].includes(id),
      title: "",
      value: id === "consoleSelect" || id === "backupSelect" ? "auto" : "",
      style: {},
      classList: {
        add(name) {
          classes.add(name);
        },
        remove(name) {
          classes.delete(name);
        },
        toggle(name, force) {
          const on = force === undefined ? !classes.has(name) : !!force;
          if (on) classes.add(name);
          else classes.delete(name);
          return on;
        },
        contains(name) {
          return classes.has(name);
        },
      },
      setAttribute(name, value) {
        attrs.set(name, String(value));
      },
      getAttribute(name) {
        return attrs.has(name) ? attrs.get(name) : null;
      },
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
    "exportStateBtn",
    "importStateBtn",
    "clearStateBtn",
    "importStateInput",
    "backupSelect",
    "importBatteryBtn",
    "downloadBatteryBtn",
    "clearBatteryBtn",
    "importBatteryInput",
    "batteryLabel",
    "screenshotBtn",
    "smokeBtn",
    "installBtn",
    "updateBtn",
    "consoleLabel",
    "frameCount",
    "fpsCounter",
    "rendererLabel",
    "audioLabel",
    "fbLabel",
    "frameHash",
    "screen",
    "dropOverlay",
  ]) {
    makeEl(id);
  }
  const importStateInputEl = elements.get("importStateInput");
  let importPickerClicks = 0;
  importStateInputEl.click = () => {
    importPickerClicks += 1;
  };
  const importBatteryInputEl = elements.get("importBatteryInput");
  let batteryPickerClicks = 0;
  importBatteryInputEl.click = () => {
    batteryPickerClicks += 1;
  };
  const canvas = elements.get("screen");
  canvas.width = 0;
  canvas.height = 0;
  canvas.getContext = (type) => (type === "webgl2" ? gl : null);

  const windowListenersDispatch = (type, event) => {
    const results = [];
    for (const fn of windowListeners.get(type) ?? []) results.push(fn(event));
    return results;
  };

  let fakePads = [];
  const padButtons = Array.from({ length: 17 }, () => ({ pressed: false, value: 0 }));
  const setPadButton = (index, pressed) => {
    padButtons[index].pressed = pressed;
    padButtons[index].value = pressed ? 1 : 0;
  };
  const fakePad = { connected: true, buttons: padButtons, axes: [0, 0, 0, 0] };

  const setInputCalls = [];
  const saveSnapshots = [];
  let loadStateOverride = null;
  const sandboxWebAssembly = {
    compile: WebAssembly.compile.bind(WebAssembly),
    Module: WebAssembly.Module,
    Memory: WebAssembly.Memory,
    instantiate: async (mod, imports) => {
      const inst = await WebAssembly.instantiate(mod, imports);
      const exp = inst.exports;
      const wrapped = {};
      for (const key of Object.keys(exp)) wrapped[key] = exp[key];
      wrapped.dust_wasm_set_input = (...args) => {
        setInputCalls.push(args);
        return exp.dust_wasm_set_input(...args);
      };
      wrapped.dust_wasm_save_state = (...args) => {
        const rc = exp.dust_wasm_save_state(...args);
        if (rc === 0 && args[2] > 0) {
          saveSnapshots.push(new Uint8Array(exp.memory.buffer, args[1] >>> 0, args[2]).slice());
        }
        return rc;
      };
      wrapped.dust_wasm_load_state = (...args) => {
        if (loadStateOverride !== null) return loadStateOverride;
        return exp.dust_wasm_load_state(...args);
      };
      return { exports: wrapped };
    },
  };

  let pendingRaf = null;
  // app.js paces frames against performance.now(); advance a virtual clock so
  // one rAF callback runs one frame without waiting in real time.
  let shellClockMs = 0;
  const shellPerformance = { now: () => shellClockMs };
  const sandbox = {
    console,
    performance: shellPerformance,
    WebAssembly: sandboxWebAssembly,
    TextEncoder,
    TextDecoder,
    Blob,
    URL: mockURL,
    location: {
      protocol: "http:",
      reload: () => {
        swReloads += 1;
      },
    },
    navigator: { getGamepads: () => fakePads, serviceWorker: swContainer },
    document: {
      getElementById: (id) => {
        if (!elements.has(id)) makeEl(id);
        return elements.get(id);
      },
      createElement: (tag) => {
        const anchor = { tagName: tag, href: "", download: "", rel: "", clicked: 0 };
        if (tag === "a") {
          anchor.click = () => {
            anchor.clicked += 1;
          };
          createdAnchors.push(anchor);
        }
        return anchor;
      },
      body: mockBody,
    },
    window: {
      addEventListener: (type, fn) => {
        const list = windowListeners.get(type) ?? [];
        list.push(fn);
        windowListeners.set(type, list);
      },
      PointerEvent: function PointerEvent() {},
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

  const shellStateChecks = [];
  function shellCheck(ok, message) {
    shellStateChecks.push(!!ok);
    return check(ok, message);
  }
  let dragOk = true;
  let dropOk = true;

  const statusEl = elements.get("status");
  for (let i = 0; i < 200 && !statusEl.textContent.startsWith("Ready"); i++) {
    await new Promise((r) => setImmediate(r));
  }
  if (!statusEl.textContent.startsWith("Ready")) {
    throw new Error(`shell boot did not complete: ${statusEl.textContent}`);
  }

  const pauseBtn = elements.get("pauseBtn");
  const resetBtn = elements.get("resetBtn");
  const saveStateBtn = elements.get("saveStateBtn");
  const loadStateBtn = elements.get("loadStateBtn");
  const exportStateBtn = elements.get("exportStateBtn");
  const importStateBtn = elements.get("importStateBtn");
  const clearStateBtn = elements.get("clearStateBtn");
  const frameCountEl = elements.get("frameCount");
  const change = listeners.get("romInput:change");
  const clickPause = listeners.get("pauseBtn:click");
  const clickReset = listeners.get("resetBtn:click");
  const clickSave = listeners.get("saveStateBtn:click");
  const clickLoad = listeners.get("loadStateBtn:click");
  const clickExport = listeners.get("exportStateBtn:click");
  const clickImport = listeners.get("importStateBtn:click");
  const clickClear = listeners.get("clearStateBtn:click");
  const importChange = listeners.get("importStateInput:change");
  const backupSelectChange = listeners.get("backupSelect:change");
  const clickImportBattery = listeners.get("importBatteryBtn:click");
  const clickDownloadBattery = listeners.get("downloadBatteryBtn:click");
  const clickClearBattery = listeners.get("clearBatteryBtn:click");
  const importBatteryChange = listeners.get("importBatteryInput:change");
  const clickScreenshot = listeners.get("screenshotBtn:click");
  if (
    !change ||
    !clickPause ||
    !clickReset ||
    !clickSave ||
    !clickLoad ||
    !clickExport ||
    !clickImport ||
    !clickClear ||
    !importChange ||
    !backupSelectChange ||
    !clickImportBattery ||
    !clickDownloadBattery ||
    !clickClearBattery ||
    !importBatteryChange ||
    !clickScreenshot
  ) {
    throw new Error("shell control listeners missing");
  }

  const filenameProbe = vm.runInContext('stateFilename("dir/Mario Kart (USA).nds", 42)', sandbox);
  shellCheck(
    filenameProbe === "dust-Mario_Kart_USA-42.dstate",
    `shell: stateFilename mismatch: ${filenameProbe}`
  );
  const screenshotNameProbe = vm.runInContext(
    'screenshotFilename("dir/Mario Kart (USA).nds", 42)',
    sandbox
  );
  shellCheck(
    screenshotNameProbe === "dust-Mario_Kart_USA-42.png",
    `shell: screenshotFilename mismatch: ${screenshotNameProbe}`
  );
  const helperBlob = vm.runInContext("exportStateBlob(new Uint8Array([1, 2, 3]))", sandbox);
  const helperBlobBytes = new Uint8Array(await helperBlob.arrayBuffer());
  shellCheck(
    helperBlob.type === "application/octet-stream" &&
      bytesEqual(helperBlobBytes, new Uint8Array([1, 2, 3])),
    "shell: exportStateBlob helper mismatch"
  );
  const helperImported = await vm.runInContext(
    "importStateBytes({ size: 3, arrayBuffer: async () => new Uint8Array([7, 8, 9]).buffer })",
    sandbox
  );
  shellCheck(
    bytesEqual(helperImported, new Uint8Array([7, 8, 9])),
    "shell: importStateBytes helper mismatch"
  );
  const emptyImportError = await vm.runInContext(
    'importStateBytes({ size: 0, arrayBuffer: async () => new ArrayBuffer(0) }).then(() => "", (e) => e.message)',
    sandbox
  );
  shellCheck(
    emptyImportError === "State file is empty",
    `shell: importStateBytes empty error mismatch: ${emptyImportError}`
  );
  const oversizedImportError = await vm.runInContext(
    'importStateBytes({ size: 64 * 1024 * 1024 + 1, arrayBuffer: async () => new ArrayBuffer(0) }).then(() => "", (e) => e.message)',
    sandbox
  );
  shellCheck(
    oversizedImportError.includes("State file too large"),
    `shell: importStateBytes size-limit error mismatch: ${oversizedImportError}`
  );

  const classifyCases = [
    ["rom.nds", 1024, true, "rom", ""],
    ["ROM.3DSX", 1024, true, "rom", ""],
    ["game.nro", 1024, true, "rom", ""],
    ["save.DSTATE", 1024, true, "state", ""],
    ["save.SAV", 512, true, "battery", ""],
    ["notes.txt", 10, false, "unsupported", "Unsupported"],
    ["empty.nds", 0, false, "rom", "empty"],
    ["empty.dstate", 0, false, "state", "empty"],
    ["empty.sav", 0, false, "battery", "empty"],
    ["huge.sav", 1024 * 1024 + 1, false, "battery", "too large"],
    ["huge.nds", 1024 * 1024 * 1024, false, "rom", "too large"],
    ["huge.dstate", 1024 * 1024 * 1024, false, "state", "too large"],
  ];
  for (const [name, size, expectedOk, expectedKind, errorText] of classifyCases) {
    const res = vm.runInContext(
      `classifyDroppedFile(${JSON.stringify(name)}, ${JSON.stringify(size)})`,
      sandbox
    );
    dropOk =
      shellCheck(
        res.ok === expectedOk &&
          res.kind === expectedKind &&
          (errorText ? String(res.error).includes(errorText) : !res.error),
        `shell: classifyDroppedFile(${name}, ${size}) mismatch: ${JSON.stringify(res)}`
      ) && dropOk;
  }

  const dropOverlayEl = elements.get("dropOverlay");
  dragOk =
    shellCheck(
      !!dropOverlayEl &&
        !dropOverlayEl.classList.contains("visible") &&
        dropOverlayEl.getAttribute("aria-hidden") === "true",
      "shell: drop overlay should start hidden"
    ) && dragOk;
  const makeDragEvent = (files, withDataTransfer = true) => {
    const event = {
      prevented: 0,
      preventDefault() {
        event.prevented += 1;
      },
      dataTransfer: withDataTransfer
        ? { types: ["Files"], files: files ?? [], dropEffect: "none" }
        : undefined,
    };
    return event;
  };
  const dragEnter = makeDragEvent([]);
  windowListenersDispatch("dragenter", dragEnter);
  dragOk =
    shellCheck(
      dragEnter.prevented === 1 &&
        dropOverlayEl.classList.contains("visible") &&
        dropOverlayEl.getAttribute("aria-hidden") === "false",
      "shell: dragenter did not show drop overlay or prevent default"
    ) && dragOk;
  const dragOver = makeDragEvent([]);
  windowListenersDispatch("dragover", dragOver);
  dragOk =
    shellCheck(
      dragOver.prevented === 1 &&
        dragOver.dataTransfer.dropEffect === "copy" &&
        dropOverlayEl.classList.contains("visible"),
      "shell: dragover did not set copy effect or keep overlay visible"
    ) && dragOk;
  windowListenersDispatch("dragleave", makeDragEvent([]));
  dragOk =
    shellCheck(
      !dropOverlayEl.classList.contains("visible") &&
        dropOverlayEl.getAttribute("aria-hidden") === "true",
      "shell: dragleave did not hide drop overlay"
    ) && dragOk;
  let noDataTransferThrew = false;
  try {
    windowListenersDispatch("dragenter", makeDragEvent([], false));
    windowListenersDispatch("dragover", makeDragEvent([], false));
    windowListenersDispatch("dragleave", makeDragEvent([], false));
  } catch {
    noDataTransferThrew = true;
  }
  dragOk =
    shellCheck(
      !noDataTransferThrew && !dropOverlayEl.classList.contains("visible"),
      "shell: drag events without DataTransfer should be ignored safely"
    ) && dragOk;

  function fakeFile(name, bytes) {
    const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    return {
      name,
      size: bytes.length,
      arrayBuffer: async () => copy,
    };
  }
  async function dropFiles(files, withDataTransfer = true) {
    const event = makeDragEvent(files, withDataTransfer);
    await Promise.all(windowListenersDispatch("drop", event));
    return event;
  }

  async function loadRom(fileName) {
    const bytes = fs.readFileSync(path.join(romDir, fileName));
    const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    await change({
      target: {
        files: [
          {
            name: fileName,
            arrayBuffer: async () => copy,
          },
        ],
      },
    });
    if (statusEl.textContent.includes("Failed")) {
      throw new Error(`shell failed to load ${fileName}: ${statusEl.textContent}`);
    }
  }

  async function importStateFile(name, bytes) {
    importStateInputEl.files = [
      {
        name,
        size: bytes.length,
        arrayBuffer: async () =>
          bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
      },
    ];
    importStateInputEl.value = `C:\\fakepath\\${name}`;
    await importChange({ target: importStateInputEl });
  }

  async function importBatteryFile(name, bytes) {
    importBatteryInputEl.files = [
      {
        name,
        size: bytes.length,
        arrayBuffer: async () =>
          bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
      },
    ];
    importBatteryInputEl.value = `C:\\fakepath\\${name}`;
    await importBatteryChange({ target: importBatteryInputEl });
  }

  async function stepFrame(label) {
    const cb = pendingRaf;
    pendingRaf = null;
    if (!cb) throw new Error(`shell rAF loop stopped ${label}: ${statusEl.textContent}`);
    shellClockMs += 1000 / 59.82600195;
    cb();
    await Promise.resolve();
  }

  let lifecycleOk = true;
  let saveOk = true;
  let restoreOk = true;
  let replayOk = true;
  let errorPathOk = true;
  let keyboardOk = true;
  let gamepadOk = true;
  let touchOk = true;
  let pauseOk = true;
  let resetOk = true;
  let fileIoOk = true;
  let batteryOk = true;
  let screenshotOk = true;
  const backupSelectEl = elements.get("backupSelect");
  const importBatteryBtn = elements.get("importBatteryBtn");
  const downloadBatteryBtn = elements.get("downloadBatteryBtn");
  const clearBatteryBtn = elements.get("clearBatteryBtn");
  const screenshotBtn = elements.get("screenshotBtn");
  const batteryLabelEl = elements.get("batteryLabel");

  lifecycleOk =
    shellCheck(
      statusEl.textContent.includes("savestates enabled") &&
        statusEl.textContent.includes("battery saves enabled"),
      `shell: boot status missing savestates/battery enabled: ${statusEl.textContent}`
    ) && lifecycleOk;
  lifecycleOk =
    shellCheck(
      pauseBtn.disabled &&
        resetBtn.disabled &&
        saveStateBtn.disabled &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        importStateBtn.disabled &&
        clearStateBtn.disabled &&
        backupSelectEl.disabled &&
        importBatteryBtn.disabled &&
        downloadBatteryBtn.disabled &&
        clearBatteryBtn.disabled &&
        screenshotBtn.disabled,
      "shell: controls should start disabled before a ROM is loaded"
    ) && lifecycleOk;
  try {
    clickSave();
    clickLoad();
  } catch (err) {
    lifecycleOk = shellCheck(false, `shell: disabled save/load threw: ${err.message}`) && lifecycleOk;
  }
  lifecycleOk =
    shellCheck(
      statusEl.textContent.startsWith("Ready"),
      `shell: disabled save/load changed status: ${statusEl.textContent}`
    ) && lifecycleOk;

  await loadRom(romFile);
  lifecycleOk =
    shellCheck(
      !pauseBtn.disabled &&
        !resetBtn.disabled &&
        !saveStateBtn.disabled &&
        !importStateBtn.disabled &&
        !backupSelectEl.disabled &&
        batteryLabelEl.textContent === "None (0 bytes)" &&
        importBatteryBtn.disabled &&
        downloadBatteryBtn.disabled &&
        clearBatteryBtn.disabled &&
        !screenshotBtn.disabled,
      `shell: pause/reset/save/import/battery controls mismatch after ROM load: battery=${batteryLabelEl.textContent}`
    ) && lifecycleOk;
  lifecycleOk =
    shellCheck(
      loadStateBtn.disabled && exportStateBtn.disabled && clearStateBtn.disabled,
      "shell: load/export/clear state should be disabled before saving"
    ) && lifecycleOk;

  for (let f = 0; f < FRAMES; f++) {
    await stepFrame(`at frame ${f}`);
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

  // Keyboard mapping matches desktop_ui: X/Z/S/A = A/B/X/Y, Q/W = L/R,
  // arrows = D-pad, Enter/Space = Start, Tab/ShiftRight = Select.
  const keyCases = [
    ["KeyX", 1 << 0],
    ["KeyZ", 1 << 1],
    ["KeyS", 1 << 2],
    ["KeyA", 1 << 3],
    ["KeyQ", 1 << 4],
    ["KeyW", 1 << 5],
    ["ArrowUp", 1 << 8],
    ["ArrowDown", 1 << 9],
    ["ArrowLeft", 1 << 10],
    ["ArrowRight", 1 << 11],
    ["Enter", 1 << 12],
    ["Space", 1 << 12],
    ["Tab", 1 << 13],
    ["ShiftRight", 1 << 13],
  ];
  for (const [code, bit] of keyCases) {
    windowListenersDispatch("keydown", { code, preventDefault() {} });
    await stepFrame(`keyboard ${code} down`);
    let call = setInputCalls[setInputCalls.length - 1];
    keyboardOk =
      shellCheck(
        !!call && call[1] === bit,
        `shell: key ${code} expected buttons=${bit} got ${call ? call[1] : "none"}`
      ) && keyboardOk;
    windowListenersDispatch("keyup", { code });
    await stepFrame(`keyboard ${code} up`);
    call = setInputCalls[setInputCalls.length - 1];
    keyboardOk =
      shellCheck(
        !!call && call[1] === 0,
        `shell: key ${code} release expected buttons=0 got ${call ? call[1] : "none"}`
      ) && keyboardOk;
  }

  fakePads = [fakePad];
  for (const [index, pressed] of [
    [0, true],
    [1, true],
    [2, true],
    [3, true],
    [4, true],
    [5, true],
    [8, true],
    [9, true],
  ]) {
    setPadButton(index, pressed);
  }
  fakePad.axes = [1, -1, 0.1, 0];
  await stepFrame("gamepad pressed");
  let padCall = setInputCalls[setInputCalls.length - 1];
  const padMask =
    (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) |
    (1 << 8) | (1 << 11) | (1 << 12) | (1 << 13);
  gamepadOk =
    shellCheck(
      !!padCall && padCall[1] === padMask,
      `shell: gamepad expected buttons=${padMask} got ${padCall ? padCall[1] : "none"}`
    ) && gamepadOk;
  gamepadOk =
    shellCheck(
      !!padCall && padCall[2] === 32767 && padCall[3] === -32768 && padCall[4] === 0 && padCall[5] === 0,
      `shell: gamepad axes mismatch: ${padCall ? padCall.slice(2, 6).join(",") : "none"}`
    ) && gamepadOk;
  for (let i = 0; i < padButtons.length; i++) setPadButton(i, false);
  fakePad.axes = [0, 0, 0, 0];
  await stepFrame("gamepad released");
  padCall = setInputCalls[setInputCalls.length - 1];
  gamepadOk =
    shellCheck(
      !!padCall && padCall[1] === 0 && padCall[2] === 0 && padCall[3] === 0 && padCall[4] === 0 && padCall[5] === 0,
      "shell: gamepad release did not clear buttons/axes"
    ) && gamepadOk;

  // On-screen touch controls (pointer events) map to the same input mask.
  const touchDown = listeners.get("touchControls:pointerdown");
  const touchUp = listeners.get("touchControls:pointerup");
  if (!touchDown || !touchUp) {
    throw new Error("shell: touch control listeners missing");
  }
  const touchButton = {
    getAttribute: (name) => (name === "data-bit" ? "0" : null),
    setPointerCapture: () => {},
  };
  touchDown({
    pointerType: "touch",
    button: 0,
    pointerId: 7,
    target: { closest: (sel) => (sel === "button[data-bit]" ? touchButton : null) },
    preventDefault() {},
  });
  await stepFrame("touch control down");
  let touchCall = setInputCalls[setInputCalls.length - 1];
  touchOk =
    shellCheck(
      !!touchCall && touchCall[1] === 1 << 0,
      `shell: touch control expected buttons=${1 << 0} got ${touchCall ? touchCall[1] : "none"}`
    ) && touchOk;
  touchUp({ pointerId: 7 });
  await stepFrame("touch control up");
  touchCall = setInputCalls[setInputCalls.length - 1];
  touchOk =
    shellCheck(
      !!touchCall && touchCall[1] === 0,
      `shell: touch control release expected buttons=0 got ${touchCall ? touchCall[1] : "none"}`
    ) && touchOk;

  const framesBeforePause = Number(frameCountEl.textContent);
  const inputCallsBeforePause = setInputCalls.length;
  clickPause();
  pauseOk = shellCheck(pauseBtn.textContent === "Resume", "shell: pause button should read Resume") && pauseOk;
  await stepFrame("paused");
  pauseOk =
    shellCheck(
      setInputCalls.length === inputCallsBeforePause &&
        Number(frameCountEl.textContent) === framesBeforePause,
      "shell: paused loop advanced core or input"
    ) && pauseOk;
  clickPause();
  pauseOk = shellCheck(pauseBtn.textContent === "Pause", "shell: resume button should read Pause") && pauseOk;
  await stepFrame("resumed");
  pauseOk =
    shellCheck(
      Number(frameCountEl.textContent) === framesBeforePause + 1,
      "shell: resume did not advance one frame"
    ) && pauseOk;

  clickReset();
  resetOk =
    shellCheck(
      statusEl.textContent === "Reset DS" && frameCountEl.textContent === "0",
      `shell: reset status/count mismatch: ${statusEl.textContent} / ${frameCountEl.textContent}`
    ) && resetOk;

  async function runPadFrames(count, start, tag) {
    for (let i = 0; i < count; i++) {
      const f = start + i;
      for (let b = 0; b < padButtons.length; b++) setPadButton(b, false);
      setPadButton([0, 1, 2, 3, 8, 9, 12, 13][f % 8], true);
      await stepFrame(`${tag} frame ${f}`);
    }
  }

  await runPadFrames(6, 0, "savestate setup");
  clickSave();
  const savedLen = saveSnapshots.length ? saveSnapshots[saveSnapshots.length - 1].length : 0;
  saveOk =
    shellCheck(
      saveSnapshots.length === 1 &&
        savedLen > 0 &&
        statusEl.textContent === `Saved DS state (${savedLen} bytes)`,
      `shell: save state ui mismatch: status=${statusEl.textContent} snapshots=${saveSnapshots.length} len=${savedLen}`
    ) && saveOk;
  saveOk =
    shellCheck(!loadStateBtn.disabled, "shell: load state should enable after save") && saveOk;
  const savedBytes = saveSnapshots[0];

  clickImport();
  fileIoOk =
    shellCheck(importPickerClicks === 1, "shell: import button did not open file picker") &&
    fileIoOk;
  clickExport();
  const exportedFile = downloads[downloads.length - 1];
  const exportedAnchor = createdAnchors[createdAnchors.length - 1];
  const exportedBytes = exportedFile
    ? new Uint8Array(await exportedFile.blob.arrayBuffer())
    : new Uint8Array();
  const exportedName = exportedAnchor?.download ?? "";
  fileIoOk =
    shellCheck(
      downloads.length === 1 &&
        createdAnchors.length === 1 &&
        bodyChildren.length === 0 &&
        exportedAnchor.clicked === 1 &&
        exportedAnchor.href === exportedFile?.url &&
        /^dust-homebrew_ds_bg4-\d+\.dstate$/.test(exportedName) &&
        exportedFile?.blob.type === "application/octet-stream" &&
        bytesEqual(exportedBytes, savedBytes) &&
        statusEl.textContent === `Exported DS state (${savedLen} bytes) to ${exportedName}`,
      `shell: export state mismatch: status=${statusEl.textContent} name=${exportedName} downloads=${downloads.length} anchors=${createdAnchors.length}`
    ) && fileIoOk;

  await runPadFrames(4, 20, "savestate advance");
  if (!captured) throw new Error("shell did not present advanced frame");
  const fbAfterAdvance = new Uint8Array(captured.pixels);

  clickClear();
  fileIoOk =
    shellCheck(
      statusEl.textContent === "Cleared saved state" &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        clearStateBtn.disabled &&
        !saveStateBtn.disabled &&
        !importStateBtn.disabled,
      `shell: clear state mismatch: status=${statusEl.textContent} loadDisabled=${loadStateBtn.disabled} exportDisabled=${exportStateBtn.disabled}`
    ) && fileIoOk;
  await importStateFile("bad.dstate", new Uint8Array([1, 2, 3, 4]));
  fileIoOk =
    shellCheck(
      statusEl.textContent === "Load state failed (rc=-1)" &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        clearStateBtn.disabled &&
        !importStateBtn.disabled &&
        importStateInputEl.value === "",
      `shell: invalid import mismatch: status=${statusEl.textContent} inputValue=${importStateInputEl.value}`
    ) && fileIoOk;
  await importStateFile("empty.dstate", new Uint8Array());
  fileIoOk =
    shellCheck(
      statusEl.textContent === "Import state error: State file is empty" &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        clearStateBtn.disabled,
      `shell: empty import mismatch: status=${statusEl.textContent}`
    ) && fileIoOk;
  await importStateFile("saved.dstate", exportedBytes);
  fileIoOk =
    shellCheck(
      statusEl.textContent === `Loaded DS state (${savedLen} bytes)` &&
        !loadStateBtn.disabled &&
        !exportStateBtn.disabled &&
        !clearStateBtn.disabled &&
        importStateInputEl.value === "",
      `shell: valid import mismatch: status=${statusEl.textContent} inputValue=${importStateInputEl.value}`
    ) && fileIoOk;
  clickSave();
  const importedResavedBytes = saveSnapshots[saveSnapshots.length - 1];
  fileIoOk =
    shellCheck(
      !!importedResavedBytes && bytesEqual(importedResavedBytes, savedBytes),
      "shell: imported state was not loaded into core immediately"
    ) && fileIoOk;

  loadStateOverride = -1;
  clickLoad();
  errorPathOk =
    shellCheck(
      statusEl.textContent === "Load state failed (rc=-1)",
      `shell: failed load error status mismatch: ${statusEl.textContent}`
    ) && errorPathOk;
  loadStateOverride = null;

  clickLoad();
  restoreOk =
    shellCheck(
      statusEl.textContent === `Loaded DS state (${savedLen} bytes)`,
      `shell: load state status mismatch: ${statusEl.textContent}`
    ) && restoreOk;
  clickSave();
  const resavedBytes = saveSnapshots[saveSnapshots.length - 1];
  restoreOk =
    shellCheck(
      !!resavedBytes && bytesEqual(resavedBytes, savedBytes),
      "shell: loaded state bytes differ from saved state"
    ) && restoreOk;

  await runPadFrames(4, 20, "savestate replay");
  if (!captured) throw new Error("shell did not present replayed frame");
  replayOk =
    shellCheck(
      bytesEqual(new Uint8Array(captured.pixels), fbAfterAdvance),
      "shell: replay after load state framebuffer differs"
    ) && replayOk;

  await loadRom("homebrew_ds.nds");
  lifecycleOk =
    shellCheck(
      statusEl.textContent.startsWith("Running homebrew_ds.nds") &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        clearStateBtn.disabled &&
        !saveStateBtn.disabled,
      `shell: new ROM did not clear saved state: status=${statusEl.textContent} loadDisabled=${loadStateBtn.disabled}`
    ) && lifecycleOk;
  await stepFrame("new rom frame");
  clickSave();
  lifecycleOk =
    shellCheck(
      statusEl.textContent.startsWith("Saved DS state") && !loadStateBtn.disabled,
      `shell: save after new ROM failed: ${statusEl.textContent}`
    ) && lifecycleOk;
  clickLoad();
  lifecycleOk =
    shellCheck(
      statusEl.textContent.startsWith("Loaded DS state"),
      `shell: load after new ROM failed: ${statusEl.textContent}`
    ) && lifecycleOk;

  // Drag/drop rejection paths and ROM/state drops.
  const noDataTransferDrop = await dropFiles([], false);
  dropOk =
    shellCheck(
      noDataTransferDrop.prevented === 1 &&
        statusEl.textContent === "Drop error: no file found",
      `shell: drop without DataTransfer mismatch: status=${statusEl.textContent}`
    ) && dropOk;
  const multiDrop = await dropFiles([
    fakeFile("one.nds", new Uint8Array([1])),
    fakeFile("two.nds", new Uint8Array([2])),
  ]);
  dropOk =
    shellCheck(
      multiDrop.prevented === 1 &&
        !dropOverlayEl.classList.contains("visible") &&
        statusEl.textContent.includes("expected exactly one file"),
      `shell: multi-file drop mismatch: status=${statusEl.textContent}`
    ) && dropOk;
  const unsupportedDrop = await dropFiles([fakeFile("notes.txt", new Uint8Array([1, 2]))]);
  dropOk =
    shellCheck(
      unsupportedDrop.prevented === 1 &&
        statusEl.textContent.includes("Unsupported file type"),
      `shell: unsupported drop mismatch: status=${statusEl.textContent}`
    ) && dropOk;
  const largeRomDrop = await dropFiles([
    {
      name: "huge.nds",
      size: 1024 * 1024 * 1024,
      arrayBuffer: async () => {
        throw new Error("should not read oversized ROM");
      },
    },
  ]);
  dropOk =
    shellCheck(
      largeRomDrop.prevented === 1 &&
        statusEl.textContent.includes("ROM file too large"),
      `shell: large ROM drop mismatch: status=${statusEl.textContent}`
    ) && dropOk;
  const largeStateDrop = await dropFiles([
    {
      name: "huge.dstate",
      size: 1024 * 1024 * 1024,
      arrayBuffer: async () => {
        throw new Error("should not read oversized state");
      },
    },
  ]);
  dropOk =
    shellCheck(
      largeStateDrop.prevented === 1 &&
        statusEl.textContent.includes("State file too large"),
      `shell: large state drop mismatch: status=${statusEl.textContent}`
    ) && dropOk;

  const stateDropBytes = saveSnapshots[saveSnapshots.length - 1];
  const stateDrop = await dropFiles([fakeFile("dropped.dstate", stateDropBytes)]);
  dropOk =
    shellCheck(
      stateDrop.prevented === 1 &&
        statusEl.textContent === `Loaded DS state (${stateDropBytes.length} bytes)` &&
        !loadStateBtn.disabled &&
        !exportStateBtn.disabled &&
        !clearStateBtn.disabled,
      `shell: state drop mismatch: status=${statusEl.textContent} len=${stateDropBytes.length}`
    ) && dropOk;
  clickSave();
  const stateDropResaved = saveSnapshots[saveSnapshots.length - 1];
  dropOk =
    shellCheck(
      !!stateDropResaved && bytesEqual(stateDropResaved, stateDropBytes),
      "shell: state drop did not apply dropped state bytes"
    ) && dropOk;

  const droppedRomBytes = fs.readFileSync(path.join(romDir, romFile));
  const romDrop = await dropFiles([fakeFile("dropped_rom.nds", droppedRomBytes)]);
  dropOk =
    shellCheck(
      romDrop.prevented === 1 &&
        statusEl.textContent.startsWith("Running dropped_rom.nds") &&
        !pauseBtn.disabled &&
        !resetBtn.disabled &&
        !saveStateBtn.disabled &&
        !importStateBtn.disabled &&
        loadStateBtn.disabled &&
        exportStateBtn.disabled &&
        clearStateBtn.disabled &&
        !dropOverlayEl.classList.contains("visible"),
      `shell: ROM drop mismatch: status=${statusEl.textContent} loadDisabled=${loadStateBtn.disabled}`
    ) && dropOk;
  await stepFrame("dropped rom frame");
  clickSave();
  dropOk =
    shellCheck(
      statusEl.textContent.startsWith("Saved DS state") && !loadStateBtn.disabled,
      `shell: dropped ROM core did not run/save: ${statusEl.textContent}`
    ) && dropOk;

  // Battery UI: backup type select, .sav import/download/clear, drop, errors.
  backupSelectEl.value = "1";
  backupSelectChange({ target: backupSelectEl });
  batteryOk =
    shellCheck(
      statusEl.textContent === "Battery backup set to EEPROM4K (512 bytes)" &&
        batteryLabelEl.textContent === "EEPROM4K (512 bytes)" &&
        !importBatteryBtn.disabled &&
        !downloadBatteryBtn.disabled &&
        !clearBatteryBtn.disabled,
      `shell: set backup type mismatch: status=${statusEl.textContent} label=${batteryLabelEl.textContent}`
    ) && batteryOk;
  clickImportBattery();
  batteryOk =
    shellCheck(batteryPickerClicks === 1, "shell: import battery button did not open file picker") &&
    batteryOk;
  await importBatteryFile("short.sav", new Uint8Array([1, 2, 3]));
  batteryOk =
    shellCheck(
      statusEl.textContent === "Battery size mismatch: expected 512 bytes, got 3" &&
        importBatteryInputEl.value === "",
      `shell: battery size mismatch status=${statusEl.textContent} value=${importBatteryInputEl.value}`
    ) && batteryOk;
  await importBatteryFile("empty.sav", new Uint8Array());
  batteryOk =
    shellCheck(
      statusEl.textContent === "Import battery error: Battery file is empty",
      `shell: empty battery import status=${statusEl.textContent}`
    ) && batteryOk;
  const batteryPattern = new Uint8Array(512);
  for (let i = 0; i < batteryPattern.length; i++) batteryPattern[i] = (i * 5 + 1) & 0xff;
  await importBatteryFile("save.sav", batteryPattern);
  batteryOk =
    shellCheck(
      statusEl.textContent === "Loaded battery save (512 bytes)" &&
        importBatteryInputEl.value === "",
      `shell: valid battery import status=${statusEl.textContent} value=${importBatteryInputEl.value}`
    ) && batteryOk;
  const downloadsBeforeBattery = downloads.length;
  const anchorsBeforeBattery = createdAnchors.length;
  clickDownloadBattery();
  const battDownload = downloads[downloads.length - 1];
  const battAnchor = createdAnchors[createdAnchors.length - 1];
  const battDownloadBytes = battDownload
    ? new Uint8Array(await battDownload.blob.arrayBuffer())
    : new Uint8Array();
  const battDownloadName = battAnchor?.download ?? "";
  batteryOk =
    shellCheck(
      downloads.length === downloadsBeforeBattery + 1 &&
        createdAnchors.length === anchorsBeforeBattery + 1 &&
        bodyChildren.length === 0 &&
        battAnchor.clicked === 1 &&
        battAnchor.href === battDownload?.url &&
        /^dust-dropped_rom-\d+\.sav$/.test(battDownloadName) &&
        battDownload?.blob.type === "application/octet-stream" &&
        bytesEqual(battDownloadBytes, batteryPattern) &&
        statusEl.textContent === `Exported DS battery (512 bytes) to ${battDownloadName}`,
      `shell: battery download mismatch: status=${statusEl.textContent} name=${battDownloadName}`
    ) && batteryOk;
  clickClearBattery();
  batteryOk =
    shellCheck(
      statusEl.textContent === "Cleared DS battery (512 bytes)" &&
        batteryLabelEl.textContent === "EEPROM4K (512 bytes)",
      `shell: clear battery mismatch: status=${statusEl.textContent}`
    ) && batteryOk;
  clickDownloadBattery();
  const clearedDownload = downloads[downloads.length - 1];
  const clearedBytes = clearedDownload
    ? new Uint8Array(await clearedDownload.blob.arrayBuffer())
    : new Uint8Array();
  batteryOk =
    shellCheck(
      clearedBytes.length === 512 && clearedBytes.every((b) => b === 0xff),
      "shell: cleared battery download was not 0xFF-filled"
    ) && batteryOk;

  const batteryPattern2 = new Uint8Array(512);
  for (let i = 0; i < batteryPattern2.length; i++) batteryPattern2[i] = (i * 3 + 7) & 0xff;
  const batteryDrop = await dropFiles([fakeFile("dropped.sav", batteryPattern2)]);
  batteryOk =
    shellCheck(
      batteryDrop.prevented === 1 &&
        statusEl.textContent === "Loaded battery save (512 bytes)" &&
        !dropOverlayEl.classList.contains("visible"),
      `shell: battery drop mismatch: status=${statusEl.textContent}`
    ) && batteryOk;
  clickDownloadBattery();
  const droppedBattDownload = downloads[downloads.length - 1];
  const droppedBattBytes = droppedBattDownload
    ? new Uint8Array(await droppedBattDownload.blob.arrayBuffer())
    : new Uint8Array();
  batteryOk =
    shellCheck(
      bytesEqual(droppedBattBytes, batteryPattern2),
      "shell: dropped battery file did not apply bytes"
    ) && batteryOk;
  const largeBatteryDrop = await dropFiles([
    {
      name: "huge.sav",
      size: 1024 * 1024 + 1,
      arrayBuffer: async () => {
        throw new Error("should not read oversized battery");
      },
    },
  ]);
  batteryOk =
    shellCheck(
      largeBatteryDrop.prevented === 1 &&
        statusEl.textContent.includes("Battery file too large"),
      `shell: large battery drop mismatch: status=${statusEl.textContent}`
    ) && batteryOk;
  backupSelectEl.value = "0";
  backupSelectChange({ target: backupSelectEl });
  batteryOk =
    shellCheck(
      statusEl.textContent === "Battery backup set to None (0 bytes)" &&
        batteryLabelEl.textContent === "None (0 bytes)" &&
        importBatteryBtn.disabled &&
        downloadBatteryBtn.disabled &&
        clearBatteryBtn.disabled,
      `shell: set backup none mismatch: status=${statusEl.textContent} label=${batteryLabelEl.textContent}`
    ) && batteryOk;
  backupSelectEl.value = "2";
  backupSelectChange({ target: backupSelectEl });
  batteryOk =
    shellCheck(
      statusEl.textContent === "Battery backup set to FRAM8K (8192 bytes)" &&
        batteryLabelEl.textContent === "FRAM8K (8192 bytes)",
      `shell: set backup FRAM8K mismatch: status=${statusEl.textContent} label=${batteryLabelEl.textContent}`
    ) && batteryOk;
  backupSelectEl.value = "auto";
  backupSelectChange({ target: backupSelectEl });
  batteryOk =
    shellCheck(
      statusEl.textContent === "Battery backup: None (0 bytes, auto)" &&
        batteryLabelEl.textContent === "None (0 bytes)" &&
        importBatteryBtn.disabled,
      `shell: auto backup reset mismatch: status=${statusEl.textContent} label=${batteryLabelEl.textContent}`
    ) && batteryOk;

  // Screenshot button: toBlob PNG download, toDataURL fallback, and error paths.
  const downloadsBeforeScreenshot = downloads.length;
  const anchorsBeforeScreenshot = createdAnchors.length;
  const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const toBlobCalls = [];
  canvas.toBlob = (cb, type) => {
    toBlobCalls.push(type);
    cb(new Blob([pngBytes], { type }));
  };
  await clickScreenshot();
  const shotFile = downloads[downloads.length - 1];
  const shotAnchor = createdAnchors[createdAnchors.length - 1];
  const shotBytes = shotFile ? new Uint8Array(await shotFile.blob.arrayBuffer()) : new Uint8Array();
  const shotName = shotAnchor?.download ?? "";
  screenshotOk =
    shellCheck(
      toBlobCalls.length === 1 &&
        toBlobCalls[0] === "image/png" &&
        downloads.length === downloadsBeforeScreenshot + 1 &&
        createdAnchors.length === anchorsBeforeScreenshot + 1 &&
        bodyChildren.length === 0 &&
        shotAnchor.clicked === 1 &&
        shotAnchor.href === shotFile?.url &&
        /^dust-dropped_rom-\d+\.png$/.test(shotName) &&
        shotFile?.blob.type === "image/png" &&
        bytesEqual(shotBytes, pngBytes) &&
        statusEl.textContent === `Saved screenshot to ${shotName}`,
      `shell: screenshot toBlob mismatch: status=${statusEl.textContent} name=${shotName} downloads=${downloads.length}`
    ) && screenshotOk;

  // Fallback when canvas.toBlob is unavailable: toDataURL('image/png') data URL anchor.
  const fallbackDataUrl = "data:image/png;base64,iVBORw0KGgo=";
  canvas.toBlob = undefined;
  canvas.toDataURL = (type) => (type === "image/png" ? fallbackDataUrl : "data:text/plain,x");
  await clickScreenshot();
  const dataAnchor = createdAnchors[createdAnchors.length - 1];
  const dataName = dataAnchor?.download ?? "";
  screenshotOk =
    shellCheck(
      downloads.length === downloadsBeforeScreenshot + 1 &&
        createdAnchors.length === anchorsBeforeScreenshot + 2 &&
        bodyChildren.length === 0 &&
        dataAnchor.clicked === 1 &&
        dataAnchor.href === fallbackDataUrl &&
        /^dust-dropped_rom-\d+\.png$/.test(dataName) &&
        statusEl.textContent === `Saved screenshot to ${dataName}`,
      `shell: screenshot toDataURL fallback mismatch: status=${statusEl.textContent} name=${dataName} href=${dataAnchor?.href}`
    ) && screenshotOk;

  // Error paths: toBlob returns null, unknown data URL, and missing canvas APIs.
  canvas.toDataURL = undefined;
  canvas.toBlob = (cb) => cb(null);
  await clickScreenshot();
  screenshotOk =
    shellCheck(
      statusEl.textContent === "Screenshot error: Screenshot capture failed (empty PNG)",
      `shell: screenshot empty blob error mismatch: ${statusEl.textContent}`
    ) && screenshotOk;

  canvas.toBlob = undefined;
  canvas.toDataURL = () => "data:text/plain;base64,QQ==";
  await clickScreenshot();
  screenshotOk =
    shellCheck(
      statusEl.textContent === "Screenshot error: Screenshot capture failed (unsupported canvas format)",
      `shell: screenshot bad data URL error mismatch: ${statusEl.textContent}`
    ) && screenshotOk;

  canvas.toDataURL = undefined;
  await clickScreenshot();
  screenshotOk =
    shellCheck(
      statusEl.textContent ===
        "Screenshot error: Browser screenshot APIs unavailable (canvas.toBlob/toDataURL)",
      `shell: screenshot missing APIs error mismatch: ${statusEl.textContent}`
    ) && screenshotOk;

  // PWA install/update UX: deferred prompt, appinstalled, updatefound -> waiting
  // worker -> SKIP_WAITING -> controllerchange reload once, plus undefined guards.
  let pwaOk = true;
  for (let i = 0; i < 50 && !swRegistrationListeners.has("updatefound"); i++) {
    await new Promise((r) => setImmediate(r));
  }
  const installBtnEl = elements.get("installBtn");
  const updateBtnEl = elements.get("updateBtn");
  pwaOk =
    shellCheck(
      swRegisterCalls.length === 1 &&
        swRegisterCalls[0] === "./sw.js" &&
        swRegistrationListeners.has("updatefound") &&
        swListeners.has("controllerchange") &&
        installBtnEl.hidden === true &&
        updateBtnEl.hidden === true &&
        vm.runInContext(
          "setupInstallPrompt({}) === false && setupSwUpdate({}) === false && setupSwUpdate({ sw: {}, registration: null }) === false",
          sandbox
        ),
      `shell: PWA setup mismatch registers=${swRegisterCalls.length} installHidden=${installBtnEl.hidden} updateHidden=${updateBtnEl.hidden}`
    ) && pwaOk;
  const freshClaimReloads = vm.runInContext(
    `(() => {
      let reloads = 0;
      const swFns = [];
      const regFns = [];
      const sw = { controller: null, addEventListener: (t, fn) => { if (t === "controllerchange") swFns.push(fn); } };
      const reg = { waiting: null, installing: null, addEventListener: (t, fn) => { if (t === "updatefound") regFns.push(fn); } };
      setupSwUpdate({ sw, registration: reg, reload: () => { reloads += 1; } });
      for (const fn of swFns) fn();
      return reloads;
    })()`,
    sandbox
  );
  pwaOk =
    shellCheck(
      freshClaimReloads === 0,
      `shell: initial clients.claim controllerchange should not reload (${freshClaimReloads})`
    ) && pwaOk;

  const makeInstallEvent = (outcome) => {
    const ev = {
      prevented: 0,
      promptCalls: 0,
      preventDefault() {
        ev.prevented += 1;
      },
      async prompt() {
        ev.promptCalls += 1;
      },
      userChoice: Promise.resolve({ outcome }),
    };
    return ev;
  };
  const installAccepted = makeInstallEvent("accepted");
  windowListenersDispatch("beforeinstallprompt", installAccepted);
  await listeners.get("installBtn:click")();
  pwaOk =
    shellCheck(
      installAccepted.prevented === 1 &&
        installAccepted.promptCalls === 1 &&
        installBtnEl.hidden === true &&
        statusEl.textContent === "App installed",
      `shell: install accepted mismatch prevented=${installAccepted.prevented} prompt=${installAccepted.promptCalls} hidden=${installBtnEl.hidden} status=${statusEl.textContent}`
    ) && pwaOk;
  const installDismissed = makeInstallEvent("dismissed");
  windowListenersDispatch("beforeinstallprompt", installDismissed);
  await listeners.get("installBtn:click")();
  pwaOk =
    shellCheck(
      installDismissed.prevented === 1 &&
        installDismissed.promptCalls === 1 &&
        installBtnEl.hidden === true &&
        statusEl.textContent === "Install dismissed",
      `shell: install dismissed mismatch prompt=${installDismissed.promptCalls} hidden=${installBtnEl.hidden} status=${statusEl.textContent}`
    ) && pwaOk;
  const installBeforeAppInstalled = makeInstallEvent("accepted");
  windowListenersDispatch("beforeinstallprompt", installBeforeAppInstalled);
  const installShown = installBtnEl.hidden === false;
  windowListenersDispatch("appinstalled", {});
  pwaOk =
    shellCheck(
      installShown && installBtnEl.hidden === true && statusEl.textContent === "App installed",
      `shell: appinstalled mismatch shown=${installShown} hidden=${installBtnEl.hidden} status=${statusEl.textContent}`
    ) && pwaOk;

  const waitingMessages = [];
  const installingWorker = {
    state: "installing",
    listeners: new Map(),
    postMessage(msg) {
      waitingMessages.push(msg);
    },
    addEventListener(type, fn) {
      const list = this.listeners.get(type) ?? [];
      list.push(fn);
      this.listeners.set(type, list);
    },
  };
  swRegistration.installing = installingWorker;
  for (const fn of swRegistrationListeners.get("updatefound") ?? []) fn();
  installingWorker.state = "installed";
  for (const fn of installingWorker.listeners.get("statechange") ?? []) fn();
  pwaOk =
    shellCheck(
      updateBtnEl.hidden === false && statusEl.textContent === "Update available",
      `shell: updatefound installed mismatch hidden=${updateBtnEl.hidden} status=${statusEl.textContent}`
    ) && pwaOk;
  swRegistration.waiting = installingWorker;
  listeners.get("updateBtn:click")();
  pwaOk =
    shellCheck(
      waitingMessages.length === 1 &&
        waitingMessages[0].type === "SKIP_WAITING" &&
        statusEl.textContent === "Updating app...",
      `shell: update button skip waiting mismatch messages=${JSON.stringify(waitingMessages)} status=${statusEl.textContent}`
    ) && pwaOk;
  for (let i = 0; i < 2; i++) {
    for (const fn of swListeners.get("controllerchange") ?? []) fn();
  }
  pwaOk =
    shellCheck(
      swReloads === 1,
      `shell: controllerchange should reload once, got ${swReloads}`
    ) && pwaOk;

  const shellStateOk =
    shellStateChecks.every(Boolean) &&
    keyboardOk &&
    gamepadOk &&
    touchOk &&
    pauseOk &&
    resetOk &&
    saveOk &&
    restoreOk &&
    replayOk &&
    errorPathOk &&
    lifecycleOk &&
    fileIoOk &&
    batteryOk &&
    screenshotOk &&
    pwaOk &&
    dragOk &&
    dropOk;
  console.log(
    [
      `SHELL_STATE_E2E rom=${romFile}`,
      `keyboard=${keyboardOk ? 1 : 0}`,
      `gamepad=${gamepadOk ? 1 : 0}`,
      `touch=${touchOk ? 1 : 0}`,
      `pause=${pauseOk ? 1 : 0}`,
      `reset=${resetOk ? 1 : 0}`,
      `save=${saveOk ? 1 : 0}`,
      `restore=${restoreOk ? 1 : 0}`,
      `replay=${replayOk ? 1 : 0}`,
      `error=${errorPathOk ? 1 : 0}`,
      `lifecycle=${lifecycleOk ? 1 : 0}`,
      `file_io=${fileIoOk ? 1 : 0}`,
      `battery=${batteryOk ? 1 : 0}`,
      `screenshot=${screenshotOk ? 1 : 0}`,
      `pwa=${pwaOk ? 1 : 0}`,
      `drag=${dragOk ? 1 : 0}`,
      `drop=${dropOk ? 1 : 0}`,
      `state_bytes=${savedLen}`,
      `ok=${shellStateOk ? 1 : 0}`,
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
  `E2E_OK roms=${ROM_CASES.length} frames=${FRAMES} ram_checked=${hasRamExport ? 1 : 0} savestate_checked=1 battery_checked=1 shell=1`
);
