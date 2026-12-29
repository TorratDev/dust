import fs from "node:fs";
import path from "node:path";
import { performance } from "node:perf_hooks";

const wasmPath = process.argv[2] ?? path.resolve("target/dust_blood.wasm");
const bytes = fs.readFileSync(wasmPath);

const mod = await WebAssembly.compile(bytes);
const requiredImports = WebAssembly.Module.imports(mod);
if (requiredImports.length > 0) {
  const names = requiredImports.map((i) => `${i.module}.${i.name} (${i.kind})`).join(", ");
  console.error(`unexpected wasm imports (must be 0): ${names}`);
  process.exit(1);
}

const instance = await WebAssembly.instantiate(mod, {});
const exports = instance.exports;

if (typeof exports.__wasm_call_ctors === "function") {
  exports.__wasm_call_ctors();
}

const targets = [
  ["ds_wasm_60f", "ds_wasm_60f", 60],
  ["ctr_wasm_60f", "ctr_wasm_60f", 60],
  ["nx_wasm_60f", "nx_wasm_60f", 60],
];

for (const [name, fnName, frames] of targets) {
  const fn = exports[fnName];
  if (typeof fn !== "function") {
    console.error(`missing wasm export: ${fnName}`);
    process.exit(1);
  }
  const t0 = performance.now();
  const res = fn();
  const elapsedMs = performance.now() - t0;
  const fps = elapsedMs > 0 ? (frames * 1000) / elapsedMs : 0;
  const checksum = BigInt.asUintN(64, res).toString();
  console.log(`WASM_E2E name=${name} frames=${frames} ms=${elapsedMs.toFixed(3)} fps=${fps.toFixed(1)} checksum=${checksum}`);
}

// Exercise opaque handle lifecycle (dust_wasm_create / set_input / run_frame / reset / destroy)
if (
  typeof exports.blood_alloc === "function" &&
  typeof exports.blood_free === "function" &&
  typeof exports.dust_wasm_create === "function" &&
  exports.memory instanceof WebAssembly.Memory
) {
  const romSize = 0x20000;
  const romPtr = exports.blood_alloc(romSize, 16) >>> 0;
  const fbPixels = 256 * 384;
  const fbPtr = exports.blood_alloc(fbPixels * 4, 16) >>> 0;
  if (romPtr !== 0 && fbPtr !== 0) {
    const mem = new Uint8Array(exports.memory.buffer);
    mem.fill(0, romPtr, romPtr + romSize);
    const dv = new DataView(exports.memory.buffer);
    // Minimal .nds header: ARM9 at 0x200 -> 0x02000000 (`b .`), ARM7 at 0x280 -> 0x02380000 (`b .`)
    dv.setUint32(romPtr + 0x20, 0x200, true);
    dv.setUint32(romPtr + 0x24, 0x02000000, true);
    dv.setUint32(romPtr + 0x28, 0x02000000, true);
    dv.setUint32(romPtr + 0x2c, 4, true);
    dv.setUint32(romPtr + 0x30, 0x280, true);
    dv.setUint32(romPtr + 0x34, 0x02380000, true);
    dv.setUint32(romPtr + 0x38, 0x02380000, true);
    dv.setUint32(romPtr + 0x3c, 4, true);
    dv.setUint32(romPtr + 0x200, 0xeafffffe, true);
    dv.setUint32(romPtr + 0x280, 0xeafffffe, true);

    if (
      typeof exports.dust_wasm_save_state !== "function" ||
      typeof exports.dust_wasm_load_state !== "function"
    ) {
      console.error("missing wasm exports: dust_wasm_save_state / dust_wasm_load_state");
      process.exit(1);
    }

    const handle = exports.dust_wasm_create(0, romPtr, romSize);
    if (handle === 0n) {
      console.error("dust_wasm_create returned null handle");
      process.exit(1);
    }

    // Savestate ABI: size query, too-small buffer, invalid bytes, round-trip.
    const neededPtr = exports.blood_alloc(8, 8) >>> 0;
    const stateQuery = exports.dust_wasm_save_state(handle, 0, 0, neededPtr, 1);
    const needed = Number(new DataView(exports.memory.buffer).getBigUint64(neededPtr, true));
    if (stateQuery !== -2 || needed <= 0) {
      console.error(`save_state query failed: rc=${stateQuery} needed=${needed}`);
      process.exit(1);
    }
    const statePtr = exports.blood_alloc(needed, 16) >>> 0;
    if (statePtr === 0) {
      console.error(`save_state buffer allocation failed: need=${needed}`);
      process.exit(1);
    }
    const stateSmall = exports.dust_wasm_save_state(handle, statePtr, needed - 1, neededPtr, 1);
    const neededAfterSmall = Number(new DataView(exports.memory.buffer).getBigUint64(neededPtr, true));
    if (stateSmall !== -2 || neededAfterSmall !== needed) {
      console.error(`save_state small buffer failed: rc=${stateSmall} needed=${neededAfterSmall}`);
      process.exit(1);
    }
    const stateSave = exports.dust_wasm_save_state(handle, statePtr, needed, neededPtr, 1);
    if (stateSave !== 0) {
      console.error(`save_state copy failed: rc=${stateSave}`);
      process.exit(1);
    }
    const savedBytes = new Uint8Array(exports.memory.buffer, statePtr, needed).slice();

    for (let f = 0; f < 3; f++) {
      exports.dust_wasm_set_input(handle, 1, 0, 0, 0, 0, 0, 0, 0);
      const rc = exports.dust_wasm_run_frame(handle, fbPtr, fbPixels, 0, 0);
      if (rc < 0) {
        console.error(`run_frame failed during savestate setup: rc=${rc} frame=${f}`);
        process.exit(1);
      }
    }

    const badPtr = exports.blood_alloc(4, 16) >>> 0;
    new Uint8Array(exports.memory.buffer).set([0x42, 0x41, 0x44, 0x21], badPtr);
    const loadBad = exports.dust_wasm_load_state(handle, badPtr, 4);
    const badHandleSave = exports.dust_wasm_save_state(0n, statePtr, needed, neededPtr, 1);
    const badHandleLoad = exports.dust_wasm_load_state(0n, badPtr, 4);
    if (loadBad >= 0 || badHandleSave !== -1 || badHandleLoad !== -1) {
      console.error(
        `savestate error cases failed: invalid=${loadBad} badSave=${badHandleSave} badLoad=${badHandleLoad}`
      );
      process.exit(1);
    }

    new Uint8Array(exports.memory.buffer).set(savedBytes, statePtr);
    const stateLoad = exports.dust_wasm_load_state(handle, statePtr, needed);
    const stateResave = exports.dust_wasm_save_state(handle, statePtr, needed, neededPtr, 1);
    const resavedBytes = new Uint8Array(exports.memory.buffer, statePtr, needed);
    let roundtripEqual = stateLoad === 0 && stateResave === 0 && resavedBytes.length === savedBytes.length;
    for (let i = 0; roundtripEqual && i < savedBytes.length; i++) {
      if (resavedBytes[i] !== savedBytes[i]) roundtripEqual = false;
    }
    if (!roundtripEqual) {
      console.error(`savestate roundtrip mismatch: load=${stateLoad} resave=${stateResave}`);
      process.exit(1);
    }

    const rcIn = exports.dust_wasm_set_input(handle, 1, 0, 0, 0, 0, 0, 0, 0);
    const rcRun = exports.dust_wasm_run_frame(handle, fbPtr, fbPixels, 0, 0);
    const rcRst = exports.dust_wasm_reset(handle);
    const rcDel = exports.dust_wasm_destroy(handle);
    const staleHandleSave = exports.dust_wasm_save_state(handle, statePtr, needed, neededPtr, 1);
    const staleHandleLoad = exports.dust_wasm_load_state(handle, statePtr, needed);
    if (
      rcIn !== 0 || rcRun < 0 || rcRst !== 0 || rcDel !== 0 ||
      staleHandleSave !== -1 || staleHandleLoad !== -1
    ) {
      console.error(
        `handle lifecycle failed: in=${rcIn} run=${rcRun} rst=${rcRst} del=${rcDel} staleSave=${staleHandleSave} staleLoad=${staleHandleLoad}`
      );
      process.exit(1);
    }
    exports.blood_free(statePtr, needed);
    exports.blood_free(neededPtr, 8);
    exports.blood_free(badPtr, 4);
    exports.blood_free(fbPtr, fbPixels * 4);
    exports.blood_free(romPtr, romSize);
    console.log(`WASM_LIFECYCLE ok=1 state_bytes=${needed}`);
    console.log("WASM_SAVESTATE ok=1 roundtrip=1 errors=1");
  }
}
