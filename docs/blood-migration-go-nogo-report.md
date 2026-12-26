# Informe Go / No-Go: Migración experimental Blood (`0.0.23`) vs Rust (`1.100.0`) en `TorratDev/dust`

Este informe consolida los resultados medidos en las Fases 0–4 del experimento comparativo **Blood vs Rust** sobre los tres emuladores de `TorratDev/dust` (**Nintendo DS**, **Nintendo 3DS** y **Nintendo Switch**), además de los targets **Web/WASM**, **RL/Agent** (`dust-agent`), **C11 ABI** (`libdust_blood_core.so`), **desktop** (`wgpu`) y **Android**.

Todos los números incluidos provienen de ejecuciones reales medidas en este entorno con puerta obligatoria de paridad **FNV-1a al 100%** entre Blood y Rust. No se ha modificado `cores/switch/src/cpu/jit/mod.rs` ni se ha añadido Blood como dependencia requerida de los crates Rust por defecto (`Cargo.lock` y `frontend/android/rust/Cargo.lock` permanecen intactos).

---

## 1. Resumen ejecutivo

- **Paridad:** 100% de coincidencia FNV-1a en las **13 pruebas `tier=micro`**, las **3 pruebas `tier=e2e`**, las **3 pruebas `--rom`** (`.nds`, `.3dsx`, `.nro`) y **`ds_wasm_60f`** nativo vs WASM.
- **Scorecard micro (media geométrica Blood / Rust):**
  - **DS:** **`1.23x`** (`tier=e2e`: **`0.06x`** por despacho naive del bus en fetch de instrucciones).
  - **3DS:** **`1.62x`** (`tier=e2e`: **`0.94x`**).
  - **Switch:** **`2.51x`** (`tier=e2e`: **`2.71x`**).
- **WASM (`dust_blood.wasm`):** **`168,687 B` raw (`164.7 KiB`) / `66,656 B` gzip-9 (`65.1 KiB`)**, **0 imports** y sin necesidad de cabeceras COOP/COEP; ejecuta los 3 núcleos headless en Node 22/V8.
- **RL multi-sesión (`rss_compare`, 8 sesiones `2ds+3ctr+3nx` × 30 frames):** Blood `cdylib` (`libdust_blood_core.so`) reduce la memoria residente de **`158,140 KiB` (`154.4 MiB`)** a **`70,136 KiB` (`68.5 MiB`)** (**`-55.6%` / `2.25x` menos RAM**) y baja el tiempo wall-clock de **`192.34 ms`** a **`129.39 ms`** (**`1.49x` más rápido**).
- **Veredicto global:** **HÍBRIDO**. Blood `0.0.23` aporta ventajas claras en **WASM**, **RL/Agent headless**, **tamaño de binario/RSS** y **compilación de bloques / núcleos HLE+intérprete** (Switch/3DS), pero **no** sustituye hoy al ecosistema Rust en **frontends** (`wgpu`, `winit`, `cpal`, `tonic`, `ndk`), en ejecución JIT máxima (`0.62x` vs Cranelift) ni en DS E2E sin rehacer el fast-path del bus.

---

## 2. Entorno, toolchains y métricas de compilación / tamaño

### 2.1 Versiones medidas

| Herramienta | Versión |
| --- | --- |
| Blood | `blood 0.0.23 (#304e45c1, store vintage #ce5d0f30)` |
| Rust / Cargo | `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0 (3acc79c0c 2026-11-05)` |
| Clang / LLD | `Ubuntu clang version 18.1.3 (1ubuntu1)` / `Ubuntu LLD 18.1.3` |
| Node.js / Python | `node v22.23.5` / `Python 3.12.16` |
| Sistema operativo | `Linux devbox 6.18.65 #1-DevBox SMP PREEMPT_DYNAMIC x86_64 GNU/Linux` |

### 2.2 Tiempos de verificación/compilación y tamaños

| Métrica | Blood | Rust |
| --- | ---: | ---: |
| Typecheck incremental (`check`) | `0.330 s` | `1.730 s` (en frío Fase 2: `80.975 s`) |
| Compilación release (incremental Fase 3) | `19.786 s` | `0.518 s` (Fase 2: `27.576 s` vs `1.604 s`) |
| Binario bench sin strip | `564,024 B` (`550.8 KiB`) | `5,712,528 B` (`5,578.6 KiB`) |
| Binario bench con strip | `550.8 KiB` | `4,771.4 KiB` |
| Pico RSS mediano (`bench.sh`) | `14,588 KiB` | `74,468 KiB` |
| Bundle WASM smoke (`dust_wasm_bench.wasm`) | `88,933 B` (`86.8 KiB`) raw / `36,707 B` (`35.8 KiB`) gzip-9 (`2.681 s`) | n/a |
| Bundle WASM completo (`dust_blood.wasm`, 0 imports) | `168,687 B` (`164.7 KiB`) raw / `66,656 B` (`65.1 KiB`) gzip-9 (`3.581 s`) | n/a |
| Librería C11 ABI (`libdust_blood_core.so`) | `358,536 B` (`350.1 KiB`) | n/a |
| Cabecera C11 (`dust_core.h`) | `2,929 B` (`2.9 KiB`) | n/a |

> **Nota:** Blood ofrece `check` muy rápido y binarios `~10.1x` más pequeños que el ejecutable release de Rust benchmark, pero su compilación release incremental (`19.786 s`) es sustancialmente más lenta que la compilación incremental de Cargo (`0.518 s`).

---

## 3. Resultados de benchmarks (`bench.sh --suite all --runs 5`)

### 3.1 `tier=micro` (13 pruebas pareadas, 100% paridad FNV-1a)

| Benchmark | Blood | Rust | Ratio (B/R) | Blood p50 / p95 (µs) | Rust p50 / p95 (µs) | Hash FNV-1a |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `ds_arm9_interp` | `117.3 MIPS` | `43.88 MIPS` | **`2.67x`** | `2032.12 / 2109.25` | `5091.88 / 6025.40` | `0x9870b3c7b38eb3fe` |
| `ds_audio_mix_16ch` | `3.834 Msamp/s` | `4.865 Msamp/s` | **`0.79x`** | `1041.77 / 1161.53` | `834.04 / 892.07` | `0x12744f4f0cc5334e` |
| `ds_soft2d_frame` | `39.12 Mpx/s` | `43.78 Mpx/s` | **`0.89x`** | `24891.50 / 25751.65` | `22263.11 / 23849.59` | `0xc734b7717af7ceba` |
| `ctr_arm11_interp` | `66.36 MIPS` | `45.97 MIPS` | **`1.44x`** | `5966.35 / 6122.49` | `8670.58 / 8767.56` | `0xb4a78212be570a87` |
| `ctr_dsp_adpcm_transfer` | `249.8 Mpx/s` | `157.6 Mpx/s` | **`1.59x`** | `7676.21 / 7763.74` | `12171.62 / 12340.50` | `0x5fb4d4164760c3d4` |
| `ctr_pica_vs_tev_wgsl` | `82,248.5 sh/s` | `44,136.5 sh/s` | **`1.86x`** | `2420.53 / 2483.70` | `4534.08 / 4614.11` | `0xdb42fefe235035f1` |
| `nx_arm64_interp` | `85.13 MIPS` | `50.80 MIPS` | **`1.68x`** | `187950.84 / 188345.80` | `314944.77 / 315300.72` | `0xbbbc7ced36693145` |
| `nx_arm64_jit_compile_500` | `1,851,097.7 blk/s` | `4,557.4 blk/s` | **`406.18x`** | `270.11 / 270.11` | `109712.76 / 109712.76` | `0x80e5bc532263e525` |
| `nx_arm64_jit_exec` | `1,028.9 MIPS` | `1,669.1 MIPS` | **`0.62x`** | `15550.08 / 15674.58` | `9585.75 / 9628.92` | `0xbbbc7ced36693145` |
| `nx_arm64_neon_matrix` | `58.90 MIPS` | `31.38 MIPS` | **`1.88x`** | `81490.58 / 82518.27` | `152952.86 / 153084.32` | `0x3dc29f109095ecdf` |
| `nx_maxwell_dma` | `2,563.1 MB/s` | `2,941.2 MB/s` | **`0.87x`** | `57531.11 / 57963.61` | `50134.83 / 50511.32` | `0xd8d9b9d396f04925` |
| `nx_maxwell_shader` | `82,388.3 sh/s` | `52,131.1 sh/s` | **`1.58x`** | `121376.53 / 122315.23` | `191823.96 / 193432.15` | `0xeeced8d3aef58b40` |
| `nx_nce_table` | `338.6 Mword/s` | `583.5 Mword/s` | **`0.58x`** | `77426.93 / 77976.16` | `44925.01 / 45178.99` | `0x5064a47aaaffe69f` |

### 3.2 `tier=e2e` (3 pruebas pareadas, 100% paridad FNV-1a)

| Benchmark | Blood | Rust (interp) | Ratio (B/R) | Blood p50 / p95 (µs) | Rust p50 / p95 (µs) | Hash FNV-1a |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `ds_e2e_headless_60f` | `29.13 FPS` | `508.3 FPS` | **`0.06x`** | `33977.43 / 37433.12` | `1913.61 / 2310.05` | `0xb3b5e77640a2deef` |
| `ctr_e2e_3dsx_600f` | `695.5 FPS` | `737.2 FPS` | **`0.94x`** | `1409.55 / 2217.05` | `1307.35 / 2199.33` | `0xc5de35650a55e7a0` |
| `nx_e2e_nro_600f` | `1,723.8 FPS` | `636.9 FPS` | **`2.71x`** | `559.24 / 1071.39` | `1537.58 / 2200.61` | `0xc1244c38f196ef39` |

### 3.3 `tier=ref` (referencias Rust con JIT / AVX2)

| Benchmark | Rust (ref) | p50 / p95 (µs) | Hash FNV-1a |
| --- | ---: | ---: | --- |
| `ds_arm9_jit_ref` | `22.94 MIPS` | `10520.44 / 10667.37` | `0x9870b3c7b38eb3fe` |
| `ds_e2e_headless_60f_jit` | `137.3 FPS` | `7251.07 / 8807.31` | `0xb3b5e77640a2deef` |
| `ds_soft2d_frame_avx2` | `34.77 Mpx/s` | `27815.26 / 29194.11` | `0xc734b7717af7ceba` |
| `ctr_arm11_jit_ref` | `159.1 MIPS` | `2436.27 / 2607.99` | `0xb4a78212be570a87` |
| `ctr_e2e_3dsx_600f_jit` | `1,687.5 FPS` | `574.38 / 841.99` | `0xc5de35650a55e7a0` |
| `nx_e2e_nro_600f_jit` | `817.5 FPS` | `1179.46 / 1696.96` | `0xc1244c38f196ef39` |

### 3.4 Pruebas con `--rom` (paridad exacta)

| Carga | Blood | Rust | Hash FNV-1a |
| --- | ---: | ---: | --- |
| `--rom tests/roms/test.nds --frames 10` | `346.2 ms` (`34031.6 / 35551.8 µs`) | `20.9 ms` (`1959.9 / 2026.3 µs`) | `10295824747449212655` |
| `--rom <temp.nro> --frames 10` (Fase 2) | Match exacto | Match exacto | `5792702021344730840` |
| `--rom <temp.3dsx> --frames 10` (Fase 2) | Match exacto | Match exacto | `17009553966378851313` |

---

## 4. WebAssembly (`packages/wasm`, cero imports, sin COOP/COEP)

`experiments/blood-dust/target/dust_blood.wasm` compila los tres núcleos (`dust_ds`, `dust_ctr`, `dust_nx`) con `caps: []` y `--export-memory` usando handles opacos `std.hot`, **0 imports** de host y sin requerir `SharedArrayBuffer` ni cabeceras `COOP`/`COEP`. Se acompañó de un shell web minimalista (WebGL2 + `AudioWorklet`) en `experiments/blood-dust/packages/wasm/web/`.

### 4.1 Smoke WASM (`dust_wasm_bench.wasm`, Node 22 / V8)

| Consola | Tiempo | Hash FNV-1a |
| --- | ---: | --- |
| `ds` | `12.169 ms` | `0x40077058f4652bbd` |
| `ctr` | `2.046 ms` | `0x1b0c6842980a86df` |
| `nx` | `1.763 ms` | `0x414afa27275cc098` |

### 4.2 E2E WASM (`dust_blood.wasm`, Node 22 / V8, `WASM_LIFECYCLE ok=1`)

| Prueba (60 frames) | Corrida `bench.sh` Fase 3 | Última re-ejecución (`run_e2e_wasm.mjs`) | Hash FNV-1a |
| --- | ---: | ---: | --- |
| `ds_wasm_60f` | `3783.296 ms` (`15.9 FPS`) | `3661.667 ms` (`16.4 FPS`) | `0xb3b5e77640a2deef` (match exacto nativo) |
| `ctr_wasm_60f` | `240.604 ms` (`249.4 FPS`) | `227.683 ms` (`263.5 FPS`) | `0xab5e03b25578b88e` |
| `nx_wasm_60f` | `100.143 ms` (`599.1 FPS`) | `98.070 ms` (`611.8 FPS`) | `0x9971d77f941af3c0` |

---

## 5. Puente C11 ABI (`libdust_blood_core.so`) y benchmark RL (`rss_compare`)

### 5.1 C11 ABI y puente Rust opcional (`blood-core`)

- [`experiments/blood-dust/packages/cabi/src/lib.blood`](../experiments/blood-dust/packages/cabi/src/lib.blood) expone los tres núcleos headless (`DS`, `3DS`, `Switch`) mediante handles generacionales `u64` thread-safe de `std.hot` y cero `std.Unsafe`.
- `experiments/blood-dust/target/libdust_blood_core.so`: **`358,536 B` (`350.1 KiB`)**; `dust_core.h`: **`2,929 B`**.
- `clang -std=c11 -Wall -Wextra` sobre [`test_cabi.c`](../experiments/blood-dust/packages/cabi/test_cabi.c): **0 avisos**, salida `CABI OK ds: layout=256x192 cmds=0`, `CABI OK 3ds: layout=400x240 cmds=2`, `CABI OK switch: layout=1280x720 cmds=1`, `ALL CABI TESTS PASSED`.
- [`common/emu-api/src/blood.rs`](../common/emu-api/src/blood.rs) carga `libdust_blood_core.so` bajo el feature no-default `blood-core` usando POSIX `dlopen`/`dlsym` (sin nuevas dependencias externas): **`emu-api --lib --features blood-core` 6/6 passed** (`0.16 s`).
- [`frontend/desktop/src/blood_gpu.rs`](../frontend/desktop/src/blood_gpu.rs) incluye un decodificador `"DGPU"` v1 para mantener el renderizado `wgpu` en el host sin readback de píxeles por frame (`decode_roundtrip_clear_and_present`: **1/1 passed**).

### 5.2 Benchmark multi-sesión RL (`frontend/agent/examples/rss_compare.rs`)

8 sesiones simultáneas (`2 × DS + 3 × 3DS + 3 × Switch`), **30 frames** por sesión, midiendo `VmRSS` y `VmHWM` desde `/proc/self/status` con todas las sesiones vivas tras una barrera de sincronización (`ADD+B` válido en `.3dsx` y `.nro`, `DUSTTEST` con CRC-16 en `.nds`):

| Backend | `wall_ms` | `vm_rss_kb` | `vm_hwm_kb` | Comparación |
| --- | ---: | ---: | ---: | --- |
| Rust (`backend=rust`, JIT default 3DS/Switch + interp DS) | `192.34 ms` | `158,140 KiB` (`154.4 MiB`) | `158,140 KiB` (`154.4 MiB`) | línea base |
| Blood (`backend=blood`, `libdust_blood_core.so`) | `129.39 ms` | `70,136 KiB` (`68.5 MiB`) | `70,136 KiB` (`68.5 MiB`) | **`1.49x` más rápido, `-55.6%` RSS (`2.25x` menos RAM)** |

---

## 6. Hallazgos arquitectónicos, bugs y limitaciones reales

1. **Bug upstream de leak en Cranelift (Switch JIT, no modificado):** En [`cores/switch/src/cpu/jit/mod.rs`](../cores/switch/src/cpu/jit/mod.rs) líneas **114–185**, `compile_block` llama incondicionalmente a `self.ctx.compile_function` incluso cuando `insns.is_empty()` (por ejemplo al toparse con `LDR`, `STR`, `DUP`, `ADD V2.4S` o `SVC`). Cada compilación vacía fuga memoria de código JIT (~8–9 KB y ~139 µs por llamada; ~8,745 compilaciones/frame y ~94 MB/frame en bucles cerrados). Este bug explica parte del bajo throughput de `nx_e2e_nro_600f_jit` (`817.5 FPS`) frente a `nx_e2e_nro_600f` en Blood (`1,723.8 FPS`).
2. **Despacho naive de bus en `packages/ds` E2E (`0.06x` vs Rust):** Mientras `ds_arm9_interp` alcanza **`2.67x`** con arrays planos, el núcleo completo [`packages/ds`](../experiments/blood-dust/packages/ds/src/arm_cpu.blood) invoca `ds_mem_read32` en cada instrucción buscada sin tabla de páginas/TLB. En contraste, `packages/nx` usa una TLB de 4096 entradas y alcanza **`2.71x`** en `nx_e2e_nro_600f`.
3. **Destructores TLS de pthread en `cdylib` de Blood `0.0.23`:** Al liberar [`BloodLib`](../common/emu-api/src/blood.rs) llamando a `dlclose`, el runtime de Blood dejaba registrado un destructor TLS (`__GI___nptl_deallocate_tsd`) apuntando dentro del `.so` desmapeado, provocando `SIGSEGV` al salir del hilo worker de `cargo test`. En [`common/emu-api/src/blood.rs`](../common/emu-api/src/blood.rs) se eliminó `dlclose` y se añadió una caché de por vida de proceso (`OnceLock<Mutex<HashMap<String, Arc<BloodSymbols>>>>`).
4. **Incidencia durante el diagnóstico de `rss_compare`:** En el primer intento, el `.3dsx` sintético escribía `0x1000` en el offset `0x14` (`rodata_seg_size`) en vez de `0x10` (`code_seg_size`), lo que hacía que `Arm11Jit` ejecutara ceros indefinidamente compilando bloques nuevos (escalando hasta `929,572 KiB` RSS en 65 s con `SVC 0x0A` en el NRO). Corregido el offset a `0x10` en `rss_compare.rs`, `blood.rs` y `test_cabi.c` y usando bucles `ADD+B`, ambas corridas concluyeron limpiamente en `< 200 ms`.
5. **Madurez del ecosistema Blood `0.0.23`:**
   - `blood lint` reporta avisos/sugerencias de estilo (sin errores de compilación).
   - No existen equivalentes nativos en Blood para `wgpu`, `winit`, `cpal`, `tonic` ni los bindings Android `ndk`.
   - En ejecución pura de código JIT compilado (`nx_arm64_jit_exec`), Blood obtiene **`0.62x`** frente a Cranelift (a cambio de **`406.18x`** mayor velocidad de compilación en `nx_arm64_jit_compile_500`).
   - El soporte **Android** (`frontend/android/rust/BLOOD_CORE.md`) se mantiene tras `--features blood-core` con el default `api-level-26` intacto; empaquetar `libdust_blood_core.so` en producción requeriría `minSdk 28` y validar cross-compilación con sysroot del NDK.

---

## 7. Veredictos Go / Híbrido / No-Go por subsistema

| Subsistema | Veredicto | Justificación basada en mediciones |
| --- | --- | --- |
| **Web / WASM** | **GO / HÍBRIDO** | `164.7 KiB` raw / `65.1 KiB` gzip-9, **0 imports**, sin COOP/COEP, paridad `ds_wasm_60f` exacta (`0xb3b5e77640a2deef`), `ctr_wasm_60f` `249.4–263.5 FPS`, `nx_wasm_60f` `599.1–611.8 FPS`. Mantener shell web JS/WebGL2 + AudioWorklet. |
| **RL / `dust-agent` headless** | **GO / HÍBRIDO** | En 8 sesiones concurrentes (`2ds+3ctr+3nx`, 30f), `libdust_blood_core.so` reduce RSS un **`55.6%`** (`70,136 KiB` vs `158,140 KiB`) y acelera `wall_ms` **`1.49x`** (`129.39 ms` vs `192.34 ms`). Ideal para granjas paralelas de RL manteniendo la API en Rust. |
| **Switch (`dust_nx`)** | **HÍBRIDO (GO en núcleo HLE/intérprete/compile)** | Micro geomean **`2.51x`**, E2E **`2.71x`** (`1,723.8 FPS` vs `636.9 FPS`), compilación **`406.18x`** más rápida; conservar `maxwell-gpu`/Cranelift (tras corregir el leak upstream) donde se exija ejecución JIT pico (`0.62x`). |
| **3DS (`dust_ctr`)** | **HÍBRIDO / CONDICIONAL** | Micro geomean **`1.62x`** (incluyendo shader/TEV `1.86x` y DSP `1.59x`), E2E **`0.94x`** (`695.5` vs `737.2 FPS`); el JIT de referencia en Rust sigue siendo **`1,687.5 FPS`**. |
| **DS (`dust_ds`)** | **NO-GO hoy (HÍBRIDO futuro)** | Aunque `ds_arm9_interp` logra **`2.67x`** (geomean micro `1.23x`), el E2E actual cae a **`0.06x`** (`29.13` vs `508.3 FPS`; `346.2 ms` vs `20.9 ms` en `test.nds`). Reevaluar solo tras añadir tabla de páginas/TLB y fast-path de bus + JIT. |
| **Frontends / `wgpu` / `agent-grpc` / Android** | **NO-GO** | Sin ecosistema equivalente a `wgpu`, `winit`, `cpal`, `tonic` o `ndk` en Blood `0.0.23`, además de cross-compilación Android pendiente y restricción de no llamar `dlclose`. Mantener en Rust usando el stream `"DGPU"` v1 para replay sin readback. |

---

## 8. Trazabilidad de Pull Requests

- **PR #59** (mergeado en `main`): experimento inicial Switch Blood vs Rust y documentación base.
- **PR #61** (mergeado en `main`): Fase 0 — paridad de crates Rust.
- **PR #62** (mergeado en `main`): Fase 1 — harness `experiments/blood-dust` y benchmarks base.
- **PR #64** (`feat/phase2-blood-nx-ctr-cores` → `main`, **CI verde**): Fase 2 — núcleos Blood `nx` y `ctr`, paridad 600f y CLI `--suite`/`--rom`.
- **PR #65** (`feat/phase3-blood-ds-core` → `feat/phase2-blood-nx-ctr-cores`, **CI verde**): Fase 3 — núcleo `dust_ds` completo headless y bundle `dust_blood.wasm` zero-import.
- **Fase 4** (`feat/phase4-blood-cabi-integration` → `feat/phase3-blood-ds-core`): librería C11 `packages/cabi`, puente `blood-core` en `emu-api`, hooks opcionales en `desktop`/`agent`/`agent-grpc`/`android`, `rss_compare.rs` y este informe.
