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

    const handle = exports.dust_wasm_create(0, romPtr, romSize);
    if (handle === 0n) {
      console.error("dust_wasm_create returned null handle");
      process.exit(1);
    }
    const rcIn = exports.dust_wasm_set_input(handle, 1, 0, 0, 0, 0, 0, 0, 0);
    const rcRun = exports.dust_wasm_run_frame(handle, fbPtr, fbPixels, 0, 0);
    const rcRst = exports.dust_wasm_reset(handle);
    const rcDel = exports.dust_wasm_destroy(handle);
    if (rcIn !== 0 || rcRun < 0 || rcRst !== 0 || rcDel !== 0) {
      console.error(`handle lifecycle failed: in=${rcIn} run=${rcRun} rst=${rcRst} del=${rcDel}`);
      process.exit(1);
    }
    exports.blood_free(fbPtr, fbPixels * 4);
    exports.blood_free(romPtr, romSize);
    console.log("WASM_LIFECYCLE ok=1");
  }
}
