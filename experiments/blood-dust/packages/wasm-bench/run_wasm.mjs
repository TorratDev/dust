import fs from "node:fs";
import path from "node:path";
import { performance } from "node:perf_hooks";

const wasmPath = process.argv[2] ?? path.resolve("target/dust_wasm_bench.wasm");
const bytes = fs.readFileSync(wasmPath);

const mod = await WebAssembly.compile(bytes);
const requiredImports = WebAssembly.Module.imports(mod);
if (requiredImports.length > 0) {
  const names = requiredImports.map((i) => `${i.module}.${i.name} (${i.kind})`).join(", ");
  console.error(`unexpected wasm imports: ${names}`);
  process.exit(1);
}

const instance = await WebAssembly.instantiate(mod, {});
const exports = instance.exports;

if (typeof exports.__wasm_call_ctors === "function") {
  exports.__wasm_call_ctors();
}

const targets = [
  ["ds", "bench_ds"],
  ["ctr", "bench_ctr"],
  ["nx", "bench_nx"],
];

for (const [name, fnName] of targets) {
  const fn = exports[fnName];
  if (typeof fn !== "function") {
    console.error(`missing wasm export: ${fnName}`);
    process.exit(1);
  }
  const t0 = performance.now();
  const res = fn();
  const elapsedMs = performance.now() - t0;
  const checksum = BigInt.asUintN(64, res).toString();
  console.log(`WASM name=${name} ms=${elapsedMs.toFixed(3)} checksum=${checksum}`);
}
