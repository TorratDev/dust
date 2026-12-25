# `experiments/blood-switch` — Comparativa Blood vs Rust para `dust` (Switch)

Proyecto experimental aislado para evaluar **Blood (`0.0.23`)** frente a las crates reales en Rust de `dust` (`cores/switch` y `render/maxwell-gpu`) sobre cargas de trabajo equivalentes verificadas con checksums FNV-1a de 64 bits.

> Documentación completa en español con todo el contexto de la comparativa (Blood vs Rattle, demos `bgba`/`bpsx`, diseño de JIT propio, capas nativas para Switch y conclusiones): [docs/blood-experiment.md](../../docs/blood-experiment.md).

## Estructura

- `package.blood` — manifiesto Blood `0.0.23` con `ffi.symbols` para `mmap`/`munmap`/`mprotect`/`memcpy`/`__clear_cache` (`@indirect`).
- `src/arm64_state.blood` — estado `@repr(C) Arm64State`, `CodeMem`, FNV-1a y generadores deterministas de cargas.
- `src/arm64_interp.blood` — intérprete AArch64 entero equivalente al subconjunto JIT de `cores/switch/src/cpu/interp/int.rs`.
- `src/jit_x64.blood` — emisor JIT x86-64 propio en Blood (`mmap` + `CacheLinux`/`CacheMac` + `@indirect`, patrón *"exits, not calls"*).
- `src/nce_scanner.blood` — port de `NceScanner::scan_text`, `encode_aarch64_b` y `encode_aarch64_bl`.
- `src/maxwell_shader.blood` — port byte-a-byte de `render/maxwell-gpu/src/shader.rs` (Maxwell SASS → IR → WGSL).
- `src/main.blood` — CLI (`--verify` y modo benchmark).
- `src/tests.blood` — tests unitarios puros (sin FFI) en Blood.
- `rust-bench/` — crate independiente (excluida del workspace raíz en `Cargo.toml`) que ejecuta las mismas cargas sobre `dust-switch` y `maxwell-gpu`.
- `bench.sh` — compila ambos binarios en release, ejecuta `--verify`, compara checksums FNV-1a e imprime latencias, throughput y tamaños de binario.

## Requisitos

- Compilador **Blood `0.0.23`** (`~/.blood/bin/blood`) + `clang` (x86-64-v3 en Linux o arm64 en macOS).
- Toolchain de Rust (`cargo` / `rustc`) del repositorio.
- `python3` (para parsear resultados y generar la tabla en `bench.sh`).

## Uso

```bash
export PATH="$HOME/.blood/bin:$PATH"

# Tests, chequeo y lint de Blood
cd experiments/blood-switch
blood test
blood check
blood lint

# Benchmark comparativo completo (verifica igualdad exacta de checksums)
./bench.sh
```

## Resultados medidos

Entorno: `Linux 6.18.65 x86_64`, `Intel(R) Xeon(R) CPU @ 2.00GHz` (4 vCPU, 15 GiB RAM), `blood 0.0.23 (#304e45c1)`, `clang 18.1.3`, `rustc 1.100.0`, `cargo 1.100.0`.

| Workload | Blood ms | Rust ms | Blood/Rust | Throughput (Blood vs Rust) | Checksum |
| --- | ---: | ---: | ---: | --- | --- |
| `arm64_interp` | 163.36 | 314.13 | 1.92× | 97.9 vs 50.9 MIPS | OK |
| `arm64_jit_exec` | 19.25 | 32.80 | 1.70× | 831.1 vs 487.8 MIPS | OK |
| `arm64_jit_compile_500` | 0.52 | 126.42 | 242.10× | 957539 vs 3955 blk/s | OK |
| `nce_scan` | 85.88 | 85.41 | 0.99× | 610.5 vs 613.8 Mword/s | OK |
| `maxwell_shader` | 129.72 | 261.62 | 2.02× | 77089 vs 38223 sh/s | OK |

Tamaño de binario (sin *strip*): Blood `330,072` bytes (`322.3 KiB`) vs Rust `3,636,704` bytes (`3,551.5 KiB`), ratio `11.02×`.

Ver el análisis honesto de cada métrica y sus diferencias de alcance en [docs/blood-experiment.md](../../docs/blood-experiment.md).
