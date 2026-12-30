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

    for (const name of [
      "dust_wasm_save_state",
      "dust_wasm_load_state",
      "dust_wasm_set_backup",
      "dust_wasm_backup_kind",
      "dust_wasm_battery_size",
      "dust_wasm_battery_read",
      "dust_wasm_battery_write",
    ]) {
      if (typeof exports[name] !== "function") {
        console.error(`missing wasm export: ${name}`);
        process.exit(1);
      }
    }

    const handle = exports.dust_wasm_create(0, romPtr, romSize);
    if (handle === 0n) {
      console.error("dust_wasm_create returned null handle");
      process.exit(1);
    }

    const bytesEqual = (a, b) => {
      if (a.length !== b.length) return false;
      for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
      return true;
    };

    // Battery backup ABI: auto kind is NONE for the synthetic ROM, manual
    // EEPROM4K, size/read/write errors, pattern round-trip and savestate restore.
    if (exports.dust_wasm_backup_kind(handle) !== 0 || exports.dust_wasm_battery_size(handle) !== 0n) {
      console.error(
        `battery initial state mismatch: kind=${exports.dust_wasm_backup_kind(handle)} size=${exports.dust_wasm_battery_size(handle)}`
      );
      process.exit(1);
    }
    if (
      exports.dust_wasm_set_backup(handle, 8) !== -2 ||
      exports.dust_wasm_set_backup(0n, 1) !== -1 ||
      exports.dust_wasm_battery_read(0n, 0, 0) !== -1 ||
      exports.dust_wasm_battery_write(0n, 0, 0) !== -1 ||
      exports.dust_wasm_battery_size(0n) !== 0n ||
      exports.dust_wasm_backup_kind(0n) !== -1
    ) {
      console.error("battery invalid handle/kind error cases failed");
      process.exit(1);
    }
    if (exports.dust_wasm_set_backup(handle, 1) !== 0) {
      console.error("dust_wasm_set_backup EEPROM4K failed");
      process.exit(1);
    }
    if (
      exports.dust_wasm_backup_kind(handle) !== 1 ||
      exports.dust_wasm_battery_size(handle) !== 512n
    ) {
      console.error(
        `battery after set mismatch: kind=${exports.dust_wasm_backup_kind(handle)} size=${exports.dust_wasm_battery_size(handle)}`
      );
      process.exit(1);
    }
    const battSize = 512;
    const battPtr = exports.blood_alloc(battSize + 1, 16) >>> 0;
    if (battPtr === 0) {
      console.error("battery buffer allocation failed");
      process.exit(1);
    }
    if (
      exports.dust_wasm_battery_read(handle, battPtr, battSize - 1) !== -2 ||
      exports.dust_wasm_battery_read(handle, battPtr, 0) !== -2
    ) {
      console.error("battery_read too-small buffer error failed");
      process.exit(1);
    }
    const initialRead = exports.dust_wasm_battery_read(handle, battPtr, battSize);
    const initialBattery = new Uint8Array(exports.memory.buffer, battPtr, battSize).slice();
    if (initialRead !== battSize || !initialBattery.every((b) => b === 0xff)) {
      console.error(`battery initial read/extend failed: rc=${initialRead}`);
      process.exit(1);
    }
    const patternA = new Uint8Array(battSize);
    for (let i = 0; i < battSize; i++) patternA[i] = (i * 7 + 3) & 0xff;
    new Uint8Array(exports.memory.buffer).set(patternA, battPtr);
    if (
      exports.dust_wasm_battery_write(handle, battPtr, battSize - 1) !== -2 ||
      exports.dust_wasm_battery_write(handle, battPtr, battSize + 1) !== -2 ||
      exports.dust_wasm_battery_write(handle, battPtr, battSize) !== 0
    ) {
      console.error("battery_write size error/ok cases failed");
      process.exit(1);
    }
    const battReadBack = exports.dust_wasm_battery_read(handle, battPtr, battSize);
    const battAfterWrite = new Uint8Array(exports.memory.buffer, battPtr, battSize).slice();
    if (battReadBack !== battSize || !bytesEqual(battAfterWrite, patternA)) {
      console.error(`battery pattern roundtrip failed: rc=${battReadBack}`);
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

    // Mutate battery after saving so load_state must restore backup bytes too.
    const patternB = new Uint8Array(battSize).fill(0xa5);
    new Uint8Array(exports.memory.buffer).set(patternB, battPtr);
    if (exports.dust_wasm_battery_write(handle, battPtr, battSize) !== 0) {
      console.error("battery mutate before load_state failed");
      process.exit(1);
    }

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
    const restoredBattRc = exports.dust_wasm_battery_read(handle, battPtr, battSize);
    const restoredBatt = new Uint8Array(exports.memory.buffer, battPtr, battSize).slice();
    if (restoredBattRc !== battSize || !bytesEqual(restoredBatt, patternA)) {
      console.error(`savestate battery restore mismatch: rc=${restoredBattRc}`);
      process.exit(1);
    }

    const rcIn = exports.dust_wasm_set_input(handle, 1, 0, 0, 0, 0, 0, 0, 0);
    const rcRun = exports.dust_wasm_run_frame(handle, fbPtr, fbPixels, 0, 0);
    const rcRst = exports.dust_wasm_reset(handle);
    const rcDel = exports.dust_wasm_destroy(handle);
    const staleHandleSave = exports.dust_wasm_save_state(handle, statePtr, needed, neededPtr, 1);
    const staleHandleLoad = exports.dust_wasm_load_state(handle, statePtr, needed);
    const staleBatteryRead = exports.dust_wasm_battery_read(handle, battPtr, battSize);
    const staleBatteryWrite = exports.dust_wasm_battery_write(handle, battPtr, battSize);
    const staleSetBackup = exports.dust_wasm_set_backup(handle, 1);
    const staleBatteryKind = exports.dust_wasm_backup_kind(handle);
    const staleBatterySize = exports.dust_wasm_battery_size(handle);
    if (
      rcIn !== 0 || rcRun < 0 || rcRst !== 0 || rcDel !== 0 ||
      staleHandleSave !== -1 || staleHandleLoad !== -1 ||
      staleBatteryRead !== -1 || staleBatteryWrite !== -1 ||
      staleSetBackup !== -1 || staleBatteryKind !== -1 || staleBatterySize !== 0n
    ) {
      console.error(
        `handle lifecycle failed: in=${rcIn} run=${rcRun} rst=${rcRst} del=${rcDel} staleSave=${staleHandleSave} staleLoad=${staleHandleLoad} staleBattery=${staleBatteryRead}/${staleBatteryWrite}/${staleSetBackup}/${staleBatteryKind}/${staleBatterySize}`
      );
      process.exit(1);
    }
    exports.blood_free(statePtr, needed);
    exports.blood_free(neededPtr, 8);
    exports.blood_free(badPtr, 4);
    exports.blood_free(battPtr, battSize + 1);
    exports.blood_free(fbPtr, fbPixels * 4);
    exports.blood_free(romPtr, romSize);
    console.log(`WASM_LIFECYCLE ok=1 state_bytes=${needed}`);
    console.log("WASM_SAVESTATE ok=1 roundtrip=1 errors=1");
    console.log("WASM_BATTERY ok=1 kind=eeprom4k size=512 roundtrip=1 errors=1 state_restore=1");
  }
}
