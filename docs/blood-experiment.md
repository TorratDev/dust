# Evaluación experimental de Blood (vs Rust y Rattle) para `dust` (Switch)

Este documento recopila el análisis técnico, las referencias verificadas, las decisiones de arquitectura (JIT propio, NCE y capas nativas para Nintendo Switch) y los resultados medidos en el proyecto experimental [`experiments/blood-switch/`](../experiments/blood-switch/) frente a las crates reales en Rust de `dust` (`cores/switch` y `render/maxwell-gpu`).

---

## 1. Contexto y comparativa inicial: Blood vs Rattle

Al evaluar lenguajes emergentes con garantías fuertes como posible reemplazo parcial o total de Rust en un emulador como `dust`, se compararon **Blood** y **Rattle**.

| Aspecto | Blood (`anomalyco/blood`) | Rattle (`anthropics/rattle`) |
| --- | --- | --- |
| Licencia y lanzamiento | MIT — 22 dic 2026 (probada `v0.0.23`, 25 dic 2026) | Apache 2.0 — 17 dic 2026 |
| Estado | Pre-alpha activo (sin compatibilidad garantizada antes de 1.0) | *Research preview* sin mantenimiento |
| Enfoque principal | Efectos tipados (`needs`/`provide`/`fails`), *property-based testing* (`std.Tape`), *finite model checking* (`pkg/verify`), *refinement types* (`where`) | Lenguaje tipo Rust con contratos `requires`/`ensures` + asistente de pruebas cúbicas `AnTT` (>230k teoremas Mathlib) + modelo formal x86-64/Linux |
| Compilación / chequeo | Chequeo incremental rápido (~0.2 s en 3.6M LOC reportados) | Sin binario precompilado: exige ~32 GiB RAM, AVX2, Bazelisk, `rustup` y 4–6 h en 12 cores para bootstrap |
| Plataformas | macOS 15+ arm64, Linux x86-64-v3/arm64 (glibc 2.27+, Clang 16+), Windows x64 (experimental), `wasm32-unknown-unknown` (SIMD128), `android-arm64` (`cdylib`, NDK API 28+) | Solo Linux x86-64 sin glibc |
| Capacidades de bajo nivel | FFI C explícito (`@indirect`, `mmap`, `mprotect`, `pthread`, `@objc`), binarios WASM 25–27 % más pequeños gzipped que Rust en benchmarks de 6 cargas | Sin `mmap`, `asm!`, `core::arch`, `union`, `repr(packed)`, `include_bytes!`, proc-macros ni gestor de paquetes |
| Advertencias conocidas | Huecos conocidos en el *ownership checker*; cripto/TLS aún sin auditar | Inviable para emulación con JIT/GPU/SO en el estado actual |

> **Nota de desambiguación:** `anomalyco/blood` (MIT, 2026) es un lenguaje distinto del proyecto de investigación anterior `jkindrix/blood`.

**Conclusión inicial:** **Rattle** solo resulta viable como experimento académico en lógica pura de CPU/ALU (en Rust hoy ya existen alternativas prácticas como **Kani** o **Verus**). **Blood** es la única opción práctica para probar partes de un emulador como `dust`, aunque su madurez pre-alpha desaconseja migrar la base principal de inmediato.

---

## 2. Referentes reales de emuladores en Blood

### 2.1 Demos web de Kit Langton (sin repo público enlazado, demos verificadas)

- **Blood Boy / `bgba`** (`https://gba.kitlangton.com/`):
  - Emulador GBA *clean-room* en Blood puro *zero-unsafe*.
  - WASM de **`65.7 KB` gzipped** (`207 KB` raw, sin WASI ni libc); **`2.4 MiB` RSS** headless (~39 MiB con *rewind* de 30 s).
  - App macOS arm64 firmada (`.dmg` de `4.1 MiB`, binario de `550 KiB`, **`7.4×`** menor que mGBA 0.10.2).
  - Rendimiento: `1258–1588 FPS` en WASM sobre Apple Silicon; nativo 1000 frames vs mGBA: `ZERO-RC` `1198/881 FPS`, `BLOOD BALL` `1256/892 FPS`.
  - Exactitud: `2,200,000/2,200,000` tests ARM7TDMI, `9/9` jsmolka, `28/34` Tonc exactos.
  - Incluye HLE skip-BIOS / BIOS 16 KiB, SRAM/Flash/EEPROM/RTC, *rewind* de 30 s, shader LCD, gamepad y 3 juegos integrados (`ZERO-RC`, `BLOOD BALL`, `BLOOD WARE`).

- **`bpsx`** (`https://psx.kitlangton.com/`, resumen técnico en `https://psx.kitlangton.com/llms.txt`):
  - Emulador PS1 (R3000A) *clean-room* en Blood puro *zero-unsafe*, con **`0` asignaciones en heap por frame**.
  - WASM de **`~336 KB` raw / `~117 KB` gzipped** (sin necesidad de cabeceras COOP/COEP).
  - Exactitud: `55,000/55,000` `SingleStepTests/r3000`, `1,150/1,150` `ps1-tests/gte/test-all`, `10/10` tests GPU VRAM exactos.
  - WebGL2 con consola 3D interactiva y 5 shaders CRT/scanline/de-dither, carga HLE `.exe` y BIOS 512 KiB `.bin/.cue/.iso`, 2 memory cards, save states `.bpsx`, rewind, GameShark, Peek/Poke/Watch, TTY, macros y API `window.bpsx`.
  - `llms.txt` documenta una capa `cabi/` (librería compartida C11) y `app/` (shell macOS con Metal/CoreAudio).

### 2.2 Proyectos open-source relevantes en GitHub

- **`maria-rcks/bcsx2`** (MIT): emulador de PlayStation 2 en Blood (macOS arm64 / Linux x86-64). Referencia directa para nuestro experimento:
  - Emisores JIT propios arm64 y x86-64 (`src/jit/asm.blood`, `src/jit/cache.blood`).
  - *Fastmem* de 4 GiB + `sigaction`/`sigaltstack` (`src/maps.blood`).
  - Reserva de código ejecutable con `mmap` (`MAP_JIT` `0x1802` + `pthread_jit_write_protect_np` + `sys_icache_invalidate` en macOS; RWX + `__clear_cache` en Linux), invocación mediante `@indirect` y el patrón ***"Exits, not calls"***.
  - Bindings directos `@objc` a Metal (`src/gs/metal.blood`).
- **`jklafka/ectoplasm`**: emulador GB/GBA/NES/SNES en Blood con shells delgadas AppKit (macOS) y SDL3 (Linux).
- **`R44VC0RP/bloom`**: motor DOOM shareware en un solo archivo (`doom.blood`, 2.359 LOC) → `34.692` bytes WASM (`16.736` bytes en Brotli).

---

## 3. Arquitectura de `dust` (Switch) y diseño de JIT propio / NCE en Blood

### 3.1 Estado actual en Rust dentro de `dust`

- [`common/arm-jit/`](../common/arm-jit/): trait `CpuBackend` (`Interpreter`, `CraneliftJit`, `Native`), `BlockCache` (mapa `HashMap<BlockKey, CompiledBlock>` indexado por página con `ChainTable` preparada pero aún sin enlazar bloques), `FastmemArena` y `SoftMmu`.
- [`cores/switch/src/cpu/jit/mod.rs`](../cores/switch/src/cpu/jit/mod.rs): JIT AArch64 basado en **Cranelift 0.116** (`opt_level("speed")`). Compila bloques de hasta 32 instrucciones (`NOP`, `MOVZ`/`MOVK`, `ADD`/`SUB` inmediato sin flags con `rn/rd < 31`, `ADD`/`SUB` registro con `shift=0, imm6=0`, `AND`/`ORR`/`EOR` registro con `shift=0, imm6=0, invert=0`, `B`/`BL`, `BR`/`BLR`/`RET`) en funciones `extern "C" fn(*mut Arm64State, *mut u8) -> u64`.
- [`cores/switch/src/cpu/nce/mod.rs`](../cores/switch/src/cpu/nce/mod.rs): `NceScanner` (detecta `SVC`, `MRS TPIDRRO_EL0` `0x5E83` y `MRS CNTVCT_EL0` `0x5F01`), `encode_aarch64_b`/`encode_aarch64_bl`, `NceTrampolineTable` y `NceBackend` (mapeo RX nativo solo en `aarch64`).
- [`cores/switch/src/cpu/interp/int.rs`](../cores/switch/src/cpu/interp/int.rs): intérprete completo AArch64 (`step_instruction`) + NEON.
- [`render/maxwell-gpu/src/shader.rs`](../render/maxwell-gpu/src/shader.rs) y [`backend.rs`](../render/maxwell-gpu/src/backend.rs): decodificador Maxwell SASS de 64 bits → `ShaderIr` → WGSL (`ir_to_wgsl`) y trait `MaxwellBackend` (`SoftwareMaxwellBackend` + `wgpu 23`).

### 3.2 Patrón de JIT propio en Blood ("Exits, not calls")

Siguiendo el diseño de `bcsx2`, un emisor JIT propio en Blood separa la generación de código de la ejecución nativa:

1. **Emisor puro y testeable en VM:** `compile_block_bytes` traduce instrucciones AArch64 a bytes máquina x86-64 (en este experimento, ABI System V AMD64 con `RDI = *mut Arm64State`, `RAX`/`RCX` como temporales y desplazamientos `disp32` `mod=10` sobre `[rdi + offset]`) sin tocar FFI, de modo que `blood test` lo valida dentro de la propia VM de Blood.
2. **Publicación ejecutable con servicios explícitos:** los servicios `JitHost`, `CacheLinux` y `CacheMac` encapsulan `mmap`/`munmap`/`memcpy`, `__clear_cache` (Linux) y `pthread_jit_write_protect_np` + `sys_icache_invalidate` (macOS), requiriendo `provide { std.Unsafe }`.
3. **Invocación vía `@indirect` y salidas limpias (*"Exits, not calls"*):** el bloque nativo nunca vuelve a llamar a funciones de Blood. Opera sobre el struct `@repr(C) Arm64State` (offsets fijos `x=0`, `sp=248`, `pc=256`, `nzcv=264`, `cycles=272`) y retorna al bucle de despacho el número de instrucciones ejecutadas (o `0` para delegar al intérprete, MMIO o `SVC`).

### 3.3 Diferencia crítica de *fastmem*: PS2 vs Nintendo Switch

- **PS2 (32-bit):** su espacio de direcciones es de **4 GiB contiguos**, por lo que `bcsx2` puede reservar un único bloque `mmap` y capturar fallos con `sigaction`/`sigaltstack`.
- **Switch (AArch64):** el espacio virtual de invitado es de **39 bits (512 GiB)** con mapeos dinámicos de Horizon OS (`svcMapMemory`, ASLR). En hosts **Android ARM64** (muchos kernels tienen VA de 39 bits) o **Web (WASM)** una reserva contigua de 512 GiB directamente no cabe.
- **Implicación arquitectónica:** en Switch es obligatorio mantener un **fallback `SoftMmu`** basado en tabla de páginas, reservando el *fastmem* completo únicamente para escritorio 64-bit con VA ≥ 48 bits.

### 3.4 Encaje de NCE en ARM64

En hosts `aarch64` (macOS Apple Silicon o Android ARM64), la ejecución nativa de código (**NCE**) escanea `.text` para localizar `SVC`, `MRS TPIDRRO_EL0` y `MRS CNTVCT_EL0`, parchea esas palabras con saltos `BL` a trampolines alineados a 16 bytes e invalida la I-cache. El módulo `nce_scanner.blood` porta la parte independiente de host (escáner + codificadores `B`/`BL`), que no requiere emisor JIT cuando guest y host comparten ISA.

---

## 4. Capas nativas para Switch en Blood (GPU, ventana, audio, Android y concurrencia)

### 4.1 Qué ofrecen hoy los paquetes oficiales (`anomalyco/blood/pkg/`)

- **`pkg/gpu`:** primitivas puras en Blood sin FFI (`service Gpu`, handles lineales, `LeaseTracker`, `FrameRing`, `LruIndex`, `Gpu.Sim`, `@budget(max_heap_allocs: 0)`). **No incluye drivers hardware.**
- **`pkg/ui`:** renderers 2D cerrados por sistema operativo (Metal en macOS, Wayland/X11 + `wgpu-native` v29 en Linux, Win32/D3D12 en Windows, `ANativeActivity`/`BloodView` + `libvulkan.so` Vulkan 1.1 en Android). **No expone una API 3D general** para implementar Maxwell.
- **`pkg/shader`:** subconjunto WGSL para fragment shaders + intérprete CPU de referencia + emisión MSL 3.x.
- **`pkg/audio`:** DSP y síntesis en Blood puro, **sin driver de salida del SO**.
- **`pkg/objc`:** llamadas de primera clase a Objective-C / Metal desde Blood.

### 4.2 Dos estrategias posibles para el backend GPU Maxwell

| Estrategia | Ventajas | Limitaciones |
| --- | --- | --- |
| **Opción A: `wgpu-native` (API C vía `extern service`)** | Un solo backend multiplataforma; reutiliza directamente `ShaderIr → WGSL`; puesta en marcha rápida. | Restringido por WebGPU/WGSL: sin *geometry shaders*, *transform feedback* ni todos los formatos ASTC/BCn de Tegra X1. |
| **Opción B: Vulkan directo (Linux/Windows/Android) + Metal directo vía `@objc` (macOS)** | Control total de estado dinámico, *push descriptors*, SPIR-V/MSL y soporte nativo de ASTC en Android ARM (enfoque Ryujinx/Yuzu). | Mayor coste de ingeniería al mantener dos backends separados y la traducción a SPIR-V y MSL. |

### 4.3 Ventana, entrada, audio, Android y multihilo

- **Desktop:** shim fino sobre **SDL3** (como `ectoplasm`), o shells nativas AppKit/CoreAudio/GameController en macOS (como `bpsx`).
- **Android (`android-arm64`, `cdylib`, NDK API 28+):** `ANativeActivity` + `libvulkan.so` + **AAudio**.
- **Concurrencia de Horizon OS (`svcArbitrateLock`, memoria compartida):** `pthread` + micro-shim en C para atómicos (siguiendo el patrón `bcsx2_see32`/`tell32`).

---

## 5. Proyecto experimental (`experiments/blood-switch/`) y metodología

El proyecto aislado [`experiments/blood-switch/`](../experiments/blood-switch/) enfrenta implementaciones equivalentes en Blood `0.0.23` y en las crates reales de Rust (`dust-switch` y `maxwell-gpu`, mediante la crate independiente [`rust-bench/`](../experiments/blood-switch/rust-bench/) excluida del workspace raíz en `Cargo.toml`).

Cada carga utiliza **generadores deterministas idénticos** y verifica **igualdad exacta de checksum FNV-1a de 64 bits** (`init = 0xCBF29CE484222325`, `prime = 0x00000100000001B3`) en [`bench.sh`](../experiments/blood-switch/bench.sh), abortando con código distinto de cero si cualquier resultado diverge:

1. **`arm64_interp`:** 16.000.004 ciclos (4 instrucciones de inicialización + 1.000.000 de iteraciones de un bucle ALU/branch de 16 instrucciones AArch64) en intérprete.
2. **`arm64_jit_exec`:** mismos 16.000.004 ciclos sobre caché JIT caliente (emisor propio x86-64 en Blood vs Cranelift 0.116 en Rust).
3. **`arm64_jit_compile_500`:** compilación en frío de 500 bloques distintos de 16 instrucciones AArch64.
4. **`nce_scan`:** escaneo de un buffer sintético `.text` de 1 MiB (`262.144` palabras) repetido 200 veces (`52.428.800` palabras totales, `3.060` traps detectados por pasada).
5. **`maxwell_shader`:** decodificación de 64 palabras Maxwell SASS + emisión WGSL para etapas `Vertex` (`2.562` B) y `Fragment` (`2.278` B), repetido 10.000 veces.

Reproducción:

```bash
export PATH="$HOME/.blood/bin:$PATH"
./experiments/blood-switch/bench.sh
```

---

## 6. Resultados medidos en esta máquina

### Entorno de ejecución

- **Host:** `Linux 6.18.65 x86_64` — `Intel(R) Xeon(R) CPU @ 2.00GHz` (4 vCPU, 15 GiB RAM).
- **Toolchains:** `blood 0.0.23 (#304e45c1, store vintage #ce5d0f30)`, `clang 18.1.3 (1ubuntu1)`, `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0 (3acc79c0c 2026-11-05)`.
- **Verificación previa:**
  - `blood test`: `4 passed; 0 failed` (tests puros en VM sin FFI).
  - `blood check`: `ok: check`.
  - `blood lint`: `ok: 0 lint findings`.
  - `./target/dust-blood-switch --verify`: `VERIFY OK` (incluye prueba de registros altos `x[24..26]` con `disp32` y codificadores `B`/`BL`).
  - `cargo test -p dust-switch -p maxwell-gpu`: `dust-switch` `8 passed; 0 failed`, `maxwell-gpu` `5 passed; 0 failed`.

### Tabla comparativa (release)

| Carga de trabajo | Blood (ms) | Rust (ms) | Blood / Rust | Throughput (Blood vs Rust) | Checksum FNV-1a |
| --- | ---: | ---: | ---: | --- | --- |
| `arm64_interp` | 163.36 | 314.13 | **1.92×** | 97.9 vs 50.9 MIPS | `13527824738976084293` (OK) |
| `arm64_jit_exec` | 19.25 | 32.80 | **1.70×** | 831.1 vs 487.8 MIPS | `13527824738976084293` (OK) |
| `arm64_jit_compile_500` | 0.52 | 126.42 | **242.10×** | 957539 vs 3955 blk/s | `9288036871766795557` (OK) |
| `nce_scan` | 85.88 | 85.41 | **0.99×** | 610.5 vs 613.8 Mword/s | `3680023508483389294` (OK) |
| `maxwell_shader` | 129.72 | 261.62 | **2.02×** | 77089 vs 38223 sh/s | `17207929629914270528` (OK) |

- **Tamaño de binario (sin *strip*):** Blood `330,072` bytes (`322.3 KiB`) vs Rust `3,636,704` bytes (`3,551.5 KiB`) — ratio **`11.02×`**.
- *(En la columna `Blood / Rust`, valores > `1.00×` indican menor tiempo de ejecución en Blood; < `1.00×` indican menor tiempo en Rust.)*

### Análisis honesto de las diferencias

Los números deben interpretarse teniendo en cuenta qué ejecuta realmente cada lado:

- **`nce_scan` (`0.99×`, `85.88 vs 85.41 ms`):** es la prueba más justa de paridad CPU pura (ambos recorren exactamente el mismo `Vec<u32>` con la misma lógica). Prácticamente empatados, confirmando que Blood genera código nativo comparable al de `rustc` vía Clang/LLVM.
- **`arm64_jit_compile_500` (`242.10×`, `0.52 vs 126.42 ms`):** compara un emisor x86-64 de una sola pasada (~`1.0 µs/bloque`) frente a Cranelift 0.116 con construcción de IR SSA, `opt_level("speed")`, `regalloc2` y `JITModule` (~`253 µs/bloque`; además la API pública `Arm64Jit::run_cycles(..., 16)` ejecuta cada bloque una vez, un coste <`0.1 µs`). No implica que Blood sea 242× más rápido que Rust, sino la **enorme ventaja de latencia de un emisor baseline *tier-0*** propio para reducir *stuttering* al compilar bloques nuevos en frío.
- **`arm64_jit_exec` (`1.70×`, `19.25 vs 32.80 ms`):** ninguno de los dos aplica *block chaining* en este experimento. En cada salto de bloque (16 instrucciones), Rust consulta `BlockCache` (`HashMap<BlockKey, CompiledBlock>` con SipHash por defecto sobre una clave de 12 bytes) mientras Blood consulta `Map<u64, u64>`. En bloques largos con reutilización de registros o código NEON/FP complejo, un compilador optimizador con asignación de registros (Cranelift o LLVM) superaría a un emisor sin *regalloc*.
- **`arm64_interp` (`1.92×`, `163.36 vs 314.13 ms`):** el intérprete de Blood solo cubre el subconjunto ALU/branch del JIT sobre un `Arm64State` compacto (280 bytes). El intérprete real de `cores/switch/src/cpu/interp/int.rs` despacha todo Cortex-A57 (loads/stores, NEON, atómicos, flags NZCV, sysregs) mediante el trait `MemoryBus64` y un estado con `v: [u128; 32]`.
- **`maxwell_shader` (`2.02×`, `129.72 vs 261.62 ms`):** ambos generan exactamente los mismos bytes WGSL (`vs_len=2562`, `fs_len=2278`). La diferencia se debe a la implementación en [`render/maxwell-gpu/src/shader.rs`](../render/maxwell-gpu/src/shader.rs), que llama a `wgsl.push_str(&format!(...))` en cada instrucción (provocando una asignación temporal de `String` por cada `IrOp` y partiendo de `String::new()` sin capacidad inicial), mientras el port en Blood escribe sobre un buffer contiguo prealocado. Es una **mejora directa y fácil de aplicar hoy mismo en Rust** (`String::with_capacity` + `std::fmt::Write`).
- **Tamaño de binario (`11.02×`):** refleja principalmente que `dust-rust-bench` enlaza Cranelift 0.116, `wgpu 23`/`naga`/`ash` y las crates completas `dust-switch` y `maxwell-gpu`, frente a un binario Blood autónomo sin dependencias externas gráficas ni framework de compilación.

---

## 7. Riesgos y recomendación pragmática para `dust`

### Riesgos de Blood `0.0.23`

- Pre-alpha sin garantía de estabilidad en sintaxis, stdlib ni ABI antes de 1.0.
- Huecos conocidos en el comprobador de *ownership* y sin auditoría en áreas de cripto/TLS.
- Ecosistema gráfico y de audio todavía incipiente (`pkg/gpu` sin drivers, `pkg/ui` cerrado a 2D, `pkg/audio` sin salida SO), lo que obliga a escribir y mantener *shims* C / `@objc` / Vulkan propios.

### Recomendación

1. **Mantener Rust como base principal de `dust` hoy.** No compensa reescribir `cores/switch` ni `render/maxwell-gpu` en Blood en fase pre-alpha.
2. **Aplicar en Rust las ganancias rápidas descubiertas por este benchmark:**
   - Sustituir `push_str(&format!(...))` por `String::with_capacity` + `write!` en `render/maxwell-gpu/src/shader.rs`.
   - Usar un hasher no criptográfico / tabla plana indexada y activar *block chaining* en `common/arm-jit/src/cache.rs`.
   - Evaluar un emisor *tier-0* propio (en Rust o como módulo separado) si la latencia de compilación en frío de Cranelift provoca *stuttering* al crecer el soporte de juegos, combinándolo con Cranelift/NCE para código caliente.
3. **Conservar `experiments/blood-switch/` como laboratorio reproducible** para seguir midiendo la evolución de Blood en futuras versiones: tamaño en WASM, ergonomía de emisores JIT propios con `@indirect`, efectos tipados y verificación de invariantes con `pkg/verify`.
