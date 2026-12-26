# Blood vs Rust Benchmark Lab (`experiments/blood-dust`)

Laboratorio unificado para comparar **Blood `0.0.23`** frente a **Rust (`dust-rust-bench`)** en cargas de emulación de **DS**, **3DS** y **Switch**, validando paridad bit a bit mediante hashes **FNV-1a de 64 bits** en todos los workloads `tier=micro`, además de humo WebAssembly (`wasm32-unknown-unknown`) sin FFI y referencias Rust `tier=ref`.

## Estructura

- `workspace.blood`: workspace de Blood `0.0.23` (`members: ["packages/*"]`).
- `packages/common/`: `dust_common` — `BenchResult`, FNV-1a (`u16`/`u32`/`u64`/bytes/`str`) y `percentiles_ns` (`caps: []`, puro).
- `packages/bench-cli/`: `dust_bench_cli` — CLI unificada (`--verify`, `--suite all|ds|3ds|switch`) y `print_bench`.
- `packages/wasm-bench/`: `dust_wasm_bench` — exportaciones `@export` puras (`bench_ds`, `bench_ctr`, `bench_nx`, `caps: []`) y `run_wasm.mjs` (Node 22).
- `rust-bench/`: crate Rust standalone con `dust-core`, `dust-soft-2d-base`, `dust-3ds`, `pica200-wgpu`, `dust-switch`, `maxwell-gpu`, `emu-api` y `horizon-hle`.
- `bench.sh`: compila Blood nativo (`BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full`), Blood WASM (`--opt z`), Rust (`RUSTFLAGS="-C target-cpu=x86-64-v3" --release`), mide `check`, tamaños y ejecuta `--verify` + `report.py`.
- `report.py`: ejecuta `N` rondas intercaladas con `os.wait4`, verifica igualdad exacta FNV-1a (código de salida `2` si hay cualquier discrepancia) y emite tablas Markdown + scorecard **Go/No-Go**.

## Inicio rápido

```bash
cd experiments/blood-dust

# Suite completa, 5 rondas intercaladas + humo WASM en Node 22
./bench.sh

# Solo una consola y más rondas, omitiendo WASM
./bench.sh --suite ds --runs 7 --skip-wasm

# Verificación de paridad interna de Blood
./target/dust-blood-bench --verify

# Pruebas unitarias en VM de todos los paquetes Blood
blood test
```

### Notas de Blood `0.0.23`

- `dust_bench_cli/package.blood` declara `ffi: Ffi {}` además de `allow_ffi: true` en `dust_nx_jit` porque `provide { std.Unsafe }` lo requiere el compilador.
- `dust_wasm_bench/package.blood` mantiene `caps: []` y cero imports externos, pero declara `ffi: Ffi { symbols: ["bench_ds", "bench_ctr", "bench_nx"] }` porque Blood `0.0.23` exige listar símbolos de `@export`.
- `print_bench` vive en `dust_bench_cli` para que `dust_common`, `dust_ds`, `dust_ctr`, `dust_nx` y `dust_wasm_bench` mantengan `caps: []` puro.

## Resultados medidos (`./bench.sh --runs 5`)

Entorno: `Linux devbox 6.18.65 x86_64`, `Intel(R) Xeon(R) CPU @ 2.00GHz` (4 vCPU, 15 GiB RAM), `blood 0.0.23 (#304e45c1)`, `clang 18.1.3`, `lld 18.1.3`, `rustc 1.100.0`, `cargo 1.100.0`, `node v22.23.5`.

| Métrica | Blood | Rust |
|---|---:|---:|
| Typecheck (`check`) | 0.332 s | 36.542 s |
| Release build | 12.213 s | 104.005 s |
| Binary size (unstripped) | 367.3 KiB | 5,099.1 KiB |
| Binary size (stripped) | 367.3 KiB | 4,350.6 KiB |
| Median peak RSS *(nota: Blood hereda suelo ~12 MiB de Python `wait4`)* | 12,564 KiB | 57,540 KiB |
| WASM build time | 4.006 s | n/a |
| WASM raw / gzip-9 | 86.8 KiB / 35.8 KiB | n/a |

### Blood WASM Smoke (Node 22 / V8, cero imports)

| Target | Time (ms) | Checksum |
|---|---:|---|
| `ds` | 16.274 | `0x40077058f4652bbd` |
| `ctr` | 2.293 | `0x1b0c6842980a86df` |
| `nx` | 1.907 | `0x414afa27275cc098` |

### Parity Benchmarks (`tier=micro`)

| Console | Workload | Unit | Blood tput | Rust tput | Blood/Rust | Blood p50/p99 (µs) | Rust p50/p99 (µs) | Checksum |
|---|---|---|---:|---:|---:|---:|---:|---|
| `ds` | `ds_arm9_interp` | `MIPS` | 116.3 | 46.00 | **2.53x** | 2054.16 / 2133.28 | 4902.70 / 5598.10 | `0x9870b3c7b38eb3fe` |
| `ds` | `ds_audio_mix_16ch` | `Msamp/s` | 3.877 | 5.189 | **0.75x** | 1050.73 / 1120.23 | 756.26 / 876.70 | `0x12744f4f0cc5334e` |
| `ds` | `ds_soft2d_frame` | `Mpx/s` | 41.09 | 44.07 | **0.93x** | 23668.80 / 24486.15 | 21919.33 / 23116.78 | `0xc734b7717af7ceba` |
| `3ds` | `ctr_arm11_interp` | `MIPS` | 69.49 | 45.36 | **1.53x** | 5673.21 / 6088.43 | 8562.49 / 9041.61 | `0xb4a78212be570a87` |
| `3ds` | `ctr_dsp_adpcm_transfer` | `Mpx/s` | 253.5 | 159.6 | **1.59x** | 7514.94 / 7917.91 | 11940.11 / 12418.08 | `0x5fb4d4164760c3d4` |
| `3ds` | `ctr_pica_vs_tev_wgsl` | `sh/s` | 83,847.8 | 44,867.6 | **1.87x** | 2347.42 / 2501.99 | 4447.74 / 4595.38 | `0xdb42fefe235035f1` |
| `switch` | `nx_arm64_interp` | `MIPS` | 87.75 | 56.45 | **1.55x** | 182332.00 / 187107.25 | 283424.70 / 283616.17 | `0xbbbc7ced36693145` |
| `switch` | `nx_arm64_jit_compile_500` | `blk/s` | 1,947,533.4 | 4,660.3 | **417.90x** | 256.74 / 256.74 | 107289.27 / 107289.27 | `0x80e5bc532263e525` |
| `switch` | `nx_arm64_jit_exec` | `MIPS` | 1,038.6 | 1,709.0 | **0.61x** | 15405.78 / 15955.80 | 9362.35 / 9423.86 | `0xbbbc7ced36693145` |
| `switch` | `nx_arm64_neon_matrix` | `MIPS` | 65.98 | 32.56 | **2.03x** | 72748.44 / 73908.59 | 147424.91 / 150560.18 | `0x3dc29f109095ecdf` |
| `switch` | `nx_maxwell_dma` | `MB/s` | 2,316.4 | 2,923.2 | **0.79x** | 63657.02 / 64354.53 | 50442.88 / 51866.90 | `0xd8d9b9d396f04925` |
| `switch` | `nx_maxwell_shader` | `sh/s` | 83,981.6 | 53,931.6 | **1.56x** | 119073.77 / 121029.24 | 185419.99 / 186152.71 | `0xeeced8d3aef58b40` |
| `switch` | `nx_nce_table` | `Mword/s` | 474.1 | 474.8 | **1.00x** | 55292.14 / 55642.24 | 55215.22 / 55946.81 | `0x5064a47aaaffe69f` |

### Reference Rust Baselines (`tier=ref`)

| Console | Workload | Unit | Rust tput | Rust p50/p99 (µs) | Checksum |
|---|---|---|---:|---:|---|
| `ds` | `ds_arm9_jit_ref` | `MIPS` | 23.48 | 9776.06 / 10741.77 | `0x9870b3c7b38eb3fe` |
| `ds` | `ds_soft2d_frame_avx2` | `Mpx/s` | 36.75 | 26641.18 / 27160.04 | `0xc734b7717af7ceba` |
| `3ds` | `ctr_arm11_jit_ref` | `MIPS` | 154.9 | 2416.47 / 2733.36 | `0xb4a78212be570a87` |

### Scorecard Go/No-Go (Fase 1)

| Consola | Paired workloads | Geomean Blood/Rust | Min | Max | Checksums | Veredicto |
|---|---:|---:|---:|---:|---|---|
| `ds` | 3 | **1.21x** | 0.75x | 2.53x | 100% MATCH | **GO** |
| `3ds` | 3 | **1.66x** | 1.53x | 1.87x | 100% MATCH | **GO** |
| `switch` | 7 | **2.68x** | 0.61x | 417.90x | 100% MATCH | **GO** |
