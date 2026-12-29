# Blood vs Rust Benchmark Lab (`experiments/blood-dust`)

Laboratorio unificado para comparar **Blood `0.0.26`** frente a **Rust (`dust-rust-bench`)** en cargas de emulación de **DS**, **3DS** y **Switch**, validando paridad bit a bit mediante hashes **FNV-1a de 64 bits** en todos los workloads `tier=micro` y en los 5 ROMs DS homebrew (4 2D + 1 3D, `--rom`), además de humo WebAssembly (`wasm32-unknown-unknown`) sin FFI y referencias Rust `tier=ref`.

## Cobertura DS actual

El núcleo DS de Blood (`packages/ds`) implementa un emulador headless con paridad verificada frente a Rust en los 5 ROMs homebrew deterministas (4 2D + 1 3D):

- **Memoria y VRAM**: mapeos reales `VRAMCNT` de todos los bancos VRAM **A–I** (BG/OBJ/paleta extendida/3D, con regiones de lectura/escritura y máscaras por banco) y layouts `WRAMCNT` 0–3 para shared WRAM 32 KiB + ARM7 private WRAM 64 KiB (`packages/ds/src/memory.blood`, `wram.blood`). Incluye I/O, DMA, timers, IRQ, IPC, Div/Sqrt y KEYINPUT.
- **2D**: renderizado Engine A y B en `gpu2d.blood`: BG0–3 en modos texto/afín/extendido/grande (modos 0–6), OBJ normal/afín/bitmap, ventanas, efectos de color/blend y brillo maestro, captura Engine A a VRAM (BG/OBJ + fuente 3D) y composición de la capa 3D.
- **3D real**: Geometry Engine GX y rasterizador software en `gpu3d*.blood` (`gpu3d.blood`, `gpu3d_io.blood`, `gpu3d_matrix.blood`, `gpu3d_geom.blood`, `gpu3d_raster.blood`): FIFO/registros GX, IRQ GX FIFO (bit 21 de IF9, con bloqueo de ack mientras la condición sigue activa), `SWAP_BUFFERS` diferido a VBlank, stacks de matrices, geometría/iluminación/clipping, rasterizado con profundidad, texturas 0–7, fog, toon, edge marking y rear-plane. `rust-bench` usa el `dust-soft-3d` real (no un stub), con paridad exacta en `homebrew_ds_3d.nds` y tests de paridad frente al soft-3d de Rust.
- **Audio/SPU**: mezclador DSP real de 16 canales (PCM8, PCM16, ADPCM, PSG wave/noise), captura de 2 unidades a RAM, avance por `step_cycles` a 32.768 kHz (`audio.blood`, `spu.blood`), alineado con el schedule de ciclos ARM7.
- **CPU y timing**: intérprete ARM946E-S (ARMv5TE) y ARM7TDMI (ARMv4T) en `arm_cpu.blood`, con Thumb, CP15, MPU, TCM, abortos (prefetch/data), hooks SWI/IRQ HLE, fastmem/caché de bloques y fast paths ARM/Thumb; `timings.blood` modela los ciclos reales de bus/fetch/datos/DMA/TCM/CP15 de ARM9 y ARM7, y `core.blood` usa un **planificador por eventos** a nivel de instrucción (VBlank/HBlank, audio, SPI/cartucho y DMA en límites de ciclo exactos). `arm9_interp.blood` contiene el ROM de benchmark ARMv5TE+Thumb.
- **BIOS HLE**: SWIs de ARM7/ARM9 (Div/Sqrt, CpuSet/FastSet, CRC16, IntrWait/VBlankIntrWait/Halt, tablas de sonido, LZ77, RL, Huffman, BitUnpack, diff-unfilter), retorno HLE de IRQ y vectores undefined (`bios_hle.blood`), con fast paths en los SWIs calientes.
- **Cartucho y periféricos**: Slot-1/ROMCTRL/AUXSPI, protocolo raw/KEY1/KEY2 con tabla KEY1 estándar integrada, descifrado/validación del secure area, padding lógico a potencia de 2, DMA DsSlot, backups EEPROM4K/FRAM/FLASH y timing (`cartridge.blood`); SPI, firmware flash, PMIC, TSC/touch, RTC bit-bang y AUDIO_WIFI_POWER (`spi_firmware.blood`), IPC ARM7/ARM9 y temporizadores/IRQ en `memory.blood`.
- **Savestates**: formato versionado (`DSSV` v8, añade `div_due`/`sqrt_due` para los deadlines de DIV/SQRT busy; v7 deja de cargar) para todos los subsistemas (`savestate.blood`); expuesto en C-ABI (`dust_core_save_state`/`dust_core_load_state`). El bundle WASM todavía no exporta `dust_wasm_save_state`/`dust_wasm_load_state`.
- **Tests**: **210** tests unitarios Blood en el workspace (`packages/ds`: CPU/MPU/TCM, VRAM/WRAM, GPU2D, GPU3D, audio/SPU, BIOS HLE, cartucho, SPI/firmware, savestates, timings y core; `packages/desktop`: CLI y schedule de input determinista; más los tests de boundary de audio, readback/escritura 16-bit de DMA, audio restart transitorio, DMA temporizado, DIV/SQRT busy/deadlines y GX FIFO IRQ/SWAP_BUFFERS); **210/210 PASS** en la última ejecución completa de `blood test`, con `blood check` OK y `tools/verify_all.sh` OK (5/5 ROMs homebrew + E2E WASM).

### Limitaciones actuales del núcleo DS

- **ROM comercial cifrado inicial**: `pokemon-heartfelt-gold.nds` (KEY1, sin BIOS externa) arranca y muestra la intro 2D/3D; en frames 500/600/650/700/758 `fb_hash` y `audio_hash` coinciden exactamente con Rust, mientras la Main RAM conserva diferencias menores (5–14 bytes, p. ej. `0x021d4400` y `0x021e17c8..cb`). Queda pendiente la paridad RAM total y el barrido completo frame a frame de ROMs comerciales.
- `0x04100010` solo hace *peek* en `ds_mem_read32` inmutable; la lectura que consume y avanza el data-port existe aparte en `ds_mem_read_cart_data32`.
- **Backups automáticos por header pendientes**: el core crea el cartucho sin tipo de backup; EEPROM/FRAM/FLASH se seleccionan explícitamente vía `set_backup`/`ds_cart_new_with_save`.
- **Display mode 3** (main memory display) sin implementar en `gpu2d.blood` (se rellena blanco), y fuente B de display FIFO de captura pendiente (`shortcut` en `gpu2d.blood`).
- Edge cases de **MPU/CP15 y diferencias finas de timing/audio** aún en pulido; la paridad de `ref660.nds` con Rust está verificada **frame a frame en frames 1..1218 con 0 frames con diferencia** en `fb`, `ram`, `audio` y `samples` (incluidas las antiguas ventanas transitorias 37–43, 602–618 y 1119–1134, y el checkpoint 1041), tras corregir el DMA HBlank/VBlank (ahora cobra ciclos de bus y avanza servicios), el bit busy de DIV/SQRT en ARM9 (delays 36/68/26) y el readback/escritura 16-bit de DMA + flanco stop/start de audio entre samples (`audio_restart_mask`). No se reclama cobertura de frames posteriores a 1218 en esta verificación.

### Arquitectura de módulos (`packages/ds/src/`)

| Módulo | Responsabilidad |
|---|---|
| `core.blood` | `DsCore`: `from_bytes`, `run_frame`, `reset`, `save_state`/`load_state`, `read_memory`/`write_memory`, E2E sintético |
| `memory.blood`, `wram.blood` | Mapa de memoria DS, VRAMCNT A–I, WRAMCNT, I/O, DMA, timers, IRQ, IPC, Div/Sqrt |
| `peripherals.blood` | Carga directa `.nds`, validación CRC-16 de header, timing de scanlines, metadata |
| `arm_cpu.blood`, `arm9_interp.blood` | CPU ARM9/ARM7 (ARMv5TE/ARMv4T, Thumb, CP15, MPU, TCM, abortos, HLE) y ROM benchmark |
| `gpu2d.blood`, `gpu3d*.blood` | Render 2D Engine A/B, captura, Geometría GX y rasterizador 3D |
| `audio.blood`, `spu.blood` | Mezclador DSP 16 canales, captura y step por ciclos |
| `bios_hle.blood`, `cartridge.blood`, `spi_firmware.blood` | SWI/IRQ HLE, Slot-1/backups, SPI/firmware/PMIC/TSC/RTC |
| `savestate.blood` | Serialización versionada (`DSSV` v8) de todo el estado del core |

## Estructura

- `workspace.blood`: workspace de Blood `0.0.26` (`members: ["packages/*"]`).
- `packages/common/`: `dust_common` — `BenchResult`, FNV-1a (`u16`/`u32`/`u64`/bytes/`str`) y `percentiles_ns` (`caps: []`, puro).
- `packages/bench-cli/`: `dust_bench_cli` — CLI unificada (`--verify`, `--suite all|ds|3ds|switch|e2e`, y `--rom <nds> --frames N` para DS que emite `ROM_RESULT` con `fb_hash`/`ram_hash`/`audio_hash`/`audio_samples`/`state_hash`) y `print_bench`.
- `packages/wasm-bench/`: `dust_wasm_bench` — exportaciones `@export` puras (`bench_ds`, `bench_ctr`, `bench_nx`, `caps: []`) y `run_wasm.mjs` (Node 22).
- `packages/desktop/`: `dust_desktop` — frontend desktop nativo en Blood (`SDL2` vía `c/sdl2_shim.c`, render directo `ABGR8888` del framebuffer, input teclado/ratón-táctil, audio por `SDL_QueueAudio`, quicksave/load, pacing 59.826 Hz y modo `--bench-frames N` con métricas `DESKTOP_BENCH`).
- `packages/wasm/`: `dust_wasm` — bundle WASM cero imports con `dust_wasm_create/set_input/run_frame/reset/destroy` y `dust_wasm_main_ram(handle, out) -> i32` (copia la Main RAM DS de 4 MiB); `run_e2e_wasm.mjs` (60 frames DS/3DS/Switch + ciclo de handles) y `run_e2e_wasm_rom.mjs` (ROMs DS homebrew + shell web) en Node 22.
- `tools/gen_homebrew_roms.py`: genera ROMs homebrew deterministas en `target/roms/` (`homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`, `homebrew_ds_affine.nds`, `homebrew_ds_3d.nds`, `homebrew_3ds.3dsx`, `homebrew_nx.nro`).
- `tools/compare_roms.py`: ejecuta ambos harness nativos sobre un ROM DS y compara `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples` (y `console`/`name`/`frames`/`state_hash` con `--require-all`).
- `tools/verify_all.sh`: verificación integral (typecheck + tests + paridad 5 ROMs + E2E WASM; admite `--skip-wasm`, `--frames N`, `--quick`).
- `rust-bench/`: crate Rust standalone con `dust-core`, `dust-soft-2d-base`, `dust-soft-3d`, `dust-3ds`, `pica200-wgpu`, `dust-switch`, `maxwell-gpu`, `emu-api` y `horizon-hle`; su binario `--rom <nds> --frames N` emite el mismo `ROM_RESULT` y usa el rasterizador `dust-soft-3d` real para el ROM 3D.
- `bench_desktop.sh`: comparativa intercalada de frontends desktop (`blood_desktop`, `blood_headless`, `rust_desktop`, `rust_desktop_blood` y `rust_headless`) con tabla Markdown, hashes `fb_hash` y métricas `emu`/`present`/`wall` ms/frame, `p50`/`p99` y FPS. Soporta `--rom`, `--rom-homebrew`, `--frames`, `--runs`, `--dummy-sdl` y `--skip-rust-desktop`.
- `bench.sh`: compila Blood nativo (`BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full`), Blood WASM completo (`--opt 3 --lto full`), Rust (`RUSTFLAGS="-C target-cpu=x86-64-v3" --release`), mide `check`, tamaños y ejecuta `--verify` + `report.py`. Con `--rom <path.nds>` ejecuta `N` rondas intercaladas Blood vs Rust sobre un ROM DS real, valida paridad con `tools/compare_roms.py` y emite la tabla `ROM_RESULT` vía `report.py`; `--rom-frames N` fija los frames por ronda (default 30), `--rom-only` omite la suite micro/e2e y `--rom-homebrew` (alias `--rom-all`) compara los 5 ROMs DS homebrew (4 2D + 3D) en un único informe.
- `report.py`: ejecuta `N` rondas intercaladas con `os.wait4`, verifica igualdad exacta FNV-1a (código de salida `2` si hay cualquier discrepancia) y emite tablas Markdown + scorecard **Go/No-Go**. También agrega múltiples salidas `ROM_RESULT` (`--rom-blood-out`/`--rom-rust-out` o `--rom-manifest`) y emite la tabla Blood vs Rust (ms/frame, FPS, speedup y paridad).

## Inicio rápido

```bash
cd experiments/blood-dust

# Suite completa, 5 rondas intercaladas + humo WASM en Node 22
./bench.sh

# Solo una consola y más rondas, omitiendo WASM
./bench.sh --suite ds --runs 7 --skip-wasm

# Comparación Blood vs Rust sobre un ROM DS real (30 frames, solo ROM)
./bench.sh --rom-only --rom /ruta/juego.nds --rom-frames 30 --runs 3

# Comparación Blood vs Rust sobre los 5 ROMs DS homebrew (4 2D + 3D, 30 frames, 1 ronda)
./bench.sh --rom-homebrew --rom-frames 30 --runs 1
# (--rom-all es alias de --rom-homebrew; admite --rom-frames N y --runs N)

# Paridad directa de un ROM y verificación integral (check/tests/5 ROMs/WASM)
python3 tools/compare_roms.py --require-all --frames 30 target/roms/homebrew_ds.nds
tools/verify_all.sh
tools/verify_all.sh --quick   # 5 frames y sin WASM

# E2E WASM (target/dust_blood.wasm) y validación de ROMs DS homebrew + shell web
node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm
node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm

# Verificación de paridad interna de Blood
./target/dust-blood-bench --verify

# Pruebas unitarias en VM de todos los paquetes Blood
blood test
```

#### ROM comercial `pokemon-heartfelt-gold.nds` (KEY1, sin BIOS externa)

Verificado en WASM/nativo contra Rust con el volcado original cifrado del usuario y el mismo ROM descifrado/padded como oráculo:

| Frames | Blood `fb_hash` = Rust | `audio_hash` = Rust | Notas |
|---:|---|---|---|
| 500 | `0x356213b998b63e55` | `0x5d51dd8cd74edf13` | Intro 2D + 3D Ho-Oh visible en ambas pantallas; RAM difiere en 14 bytes |
| 600 | `0x44b146c475bf9dbb` | `0x3c507c440c4c9167` | Logo Heartfelt Gold + Ho-Oh 3D; RAM difiere en 14 bytes |
| 650 | `0x2bf6287733bc7f3f` | `0x187090e68048790b` | RAM difiere en 14 bytes |
| 700 | `0xba661f9afbde2325` | `0x9a3af08a6662a489` | Transición; RAM difiere en 5 bytes |
| 758 | `0xba8db57305eb81c5` | `0xbab7878a699e5494` | RAM difiere en 5 bytes |

Los fixes clave fueron el soporte KEY1/secure area/padding/DMA DsSlot del cartucho y, en el núcleo, la IRQ del GX FIFO (`IF9` bit 21) más el `SWAP_BUFFERS` diferido a VBlank (antes se hacía swap incondicional cada frame y se perdían frames 3D vacíos).

### WASM E2E y ROMs homebrew DS (2D + 3D)

`gen_homebrew_roms.py` añade cuatro escenas DS deterministas a `target/roms/` además del ROM base `homebrew_ds.nds`:

- `homebrew_ds_bg4.nds`: BG0/BG1 en modo 0 con tiles 4bpp, paletas, scroll y 16 sprites OBJ (algunos de 16×16).
- `homebrew_ds_obj.nds`: BG1 de fondo y 24 sprites OBJ con distintas formas/tamaños, prioridad, paleta y flips.
- `homebrew_ds_affine.nds`: BG2/BG3 afines (matrices PA/PB/PC/PD y puntos de referencia, con wrap) y 8 sprites OBJ.
- `homebrew_ds_3d.nds`: escena 3D GX determinista (SHA-256 `5aa48e024ccf4a10e806aefd270b2c8e4b5efa434b0d03e2b65558fa93a1e432`): VRAM A como textura 16×16 4bpp, paleta en VRAM E, BG1 2D de fondo y un quad texturizado a pantalla completa reconstruido con `SWAP_BUFFERS` cada frame, sincronizado con VBlank.

`run_e2e_wasm.mjs` comprueba cero imports WASM, checksums de 60 frames para `ds`/`ctr`/`nx` y el ciclo de vida de handles. `run_e2e_wasm_rom.mjs` ejecuta 30 frames con entradas sobre los ROMs DS configurados en `target/roms` (o `DUST_ROMS_DIR`) y valida `fb_hash`, `audio_hash`, `audio_samples`, audio silencioso, colores del framebuffer y `ram_hash` vía la exportación `dust_wasm_main_ram(handle: u64, out: [u8]) -> i32` (devuelve bytes copiados de la Main RAM DS; `ram_checked=1`). También arranca `packages/wasm/web/app.js` en una VM Node con stubs DOM/WebGL sobre `homebrew_ds_bg4.nds` y verifica que la textura de 256×384 tiene contenido. Sin `dust_wasm_main_ram`, el script emite `RAM_CHECK skipped=1`. El ROM 3D también se cubre en la paridad nativa Blood vs Rust (`bench.sh --rom-homebrew` y `tools/verify_all.sh`).

Hashes de paridad conocidos (30 frames, Blood nativo = Rust; el E2E WASM cubre los 5 ROMs, 2D + 3D):

| ROM | `fb_hash` | `ram_hash` | `audio_hash` | `audio_samples` |
|---|---|---|---|---|
| `homebrew_ds.nds` | `0xd441745aa1af2325` | `0x9b79f9d4d797d648` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_bg4.nds` | `0x85b79a202ddf56aa` | `0xea132a7998f7864a` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_obj.nds` | `0x9a024109e3df4494` | `0xe58ca7d9e4a44d91` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_affine.nds` | `0x4bb1203367c3b2b8` | `0x4e50d1cf4d6697af` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_3d.nds` | `0xbc52c854787b4034` | `0x79a86007adf5db9d` | `0x5ed6b8c6a1c4c415` | 32822 |

En estos ROMs homebrew el audio está en silencio (todas las muestras a cero, por lo que `audio_hash` es el FNV-1a de esa secuencia) y `audio_samples` corresponde a 30 frames (29×1094 + 1096).

#### Estado de paridad y rendimiento final medido

> Medición final del **2026-12-27** con el binario Blood actual (`target/dust-blood-bench`, `--release --opt 3 --lto full`, `BLOOD_CPU=x86-64-v3`) y Rust release (`rust-bench/target/release/dust-rust-bench`, `RUSTFLAGS="-C target-cpu=x86-64-v3"`) tras los fixes de DMA temporizado, DIV/SQRT busy, planificador optimizado y `arm_cpu`/`timings` optimizados. Las tablas de Fase 1/5 en `docs/blood-migration-go-nogo-report.md` son históricas.

- **Paridad real 5/5**: `taskset -c 0,2 ./bench.sh --rom-homebrew --rom-frames 30 --runs 5` y `tools/verify_all.sh` verifican `MATCH` exacto en `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples`, `console`, `name`, `frames` y `state_hash` para los 5 ROMs (4 2D + 3D), comparando Blood contra el `dust-soft-3d` real de `rust-bench`.
- **Método**: `taskset -c 0,2 ./bench.sh --rom-homebrew --rom-frames 30 --runs 5` (5 rondas intercaladas Blood/Rust, mediana), Blood `BLOOD_CPU=x86-64-v3 blood build dust_bench_cli.main --release --opt 3 --lto full`, Rust `RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release`. Entorno: i5-6200U @ 2.30 GHz (4 vCPU / 2 núcleos físicos), 7.6 GiB, Linux Mint 22.3 / kernel 7.0.0-56-generic, `blood 0.0.25` local (workspace fijado a `0.0.23` con `BLOOD_TOOLCHAIN=local`), `rustc 1.99.1`, `clang/lld 18.1.3`, `node v22.23.2`. **Carga:** escritorio activo (load average ≈1.94 durante la medición: opencode/Xorg/brave); rondas intercaladas para compensar. Binarios verificados por sha256 (`dust-blood-bench` `911fff8b…`, `dust-rust-bench` `108398db…`).

| ROM | Frames | Blood ms/frame | Rust ms/frame | Blood FPS | Rust FPS | Blood/Rust | Paridad |
|---|---:|---:|---:|---:|---:|---:|---|
| `homebrew_ds.nds` | 30 | 4.267 | 1.966 | 234.38 | 508.70 | **0.46x** | PASS |
| `homebrew_ds_bg4.nds` | 30 | 4.447 | 1.741 | 224.86 | 574.22 | **0.39x** | PASS |
| `homebrew_ds_obj.nds` | 30 | 4.386 | 1.663 | 228.01 | 601.17 | **0.38x** | PASS |
| `homebrew_ds_affine.nds` | 30 | 4.583 | 1.835 | 218.18 | 544.93 | **0.40x** | PASS |
| `homebrew_ds_3d.nds` | 30 | 4.073 | 3.348 | 245.52 | 298.71 | **0.82x** | PASS |
| **2D (4 ROMs, media/geomean)** | 30 | **4.421** | **1.801** | **226.21** | **555.17** | **0.41x** | PASS |
| **Total / geomean (5 ROMs)** | 150 | 21.756 (suma) | 10.553 (suma) | 229.82 | 473.80 | **0.47x** | PASS |

> **Resumen final:** 2D **≈0.41x** Rust (0.38–0.46x por ROM), 3D **0.82x** (con paridad exacta de hashes). La línea base histórica inicial (4 ROMs 2D, `--runs 1`, antes de las optimizaciones) era ≈0.14x; el snapshot provisional anterior (2D ≈0.55–0.65x, 3D ≈0.91x) quedó sustituido por esta medición final.

#### ROM real `ref660.nds` (POKE DUNGEON / APHP)

Paridad Blood vs Rust verificada con `python3 tools/compare_roms.py --require-all --frames <N> /ruta/ref660.nds`: **paridad exacta frame a frame en frames 1..1218, 0 frames con diferencia** en `fb`, `ram`, `audio` y `samples` (incluidas las antiguas ventanas transitorias 37–43, 602–618 y 1119–1134, y el checkpoint 1041). Los fixes clave fueron el DMA HBlank/VBlank (ahora cobra ciclos de bus y avanza servicios), el bit busy de DIV/SQRT en ARM9 (delays 36/68/26), el readback/escritura 16-bit de DMA y el flanco stop/start de audio entre samples (`audio_restart_mask`). No se reclama cobertura de frames posteriores a 1218 en esta verificación.

| Frames | `fb_hash` | `ram_hash` | `audio_hash` | `audio_samples` | `state_hash` |
|---:|---|---|---|---:|---|
| 1200 | `0x649bc2506503483f` | `0x0a93260846fa9afe` | `0x382df330d2c984ba` | 1312944 | `0x21351dfda97b5cc9` |
| 1218 | `0xa34368612471701d` | `0xa95cedfbf9de1c4c` | `0x6b5371c37fc98826` | 1332638 | `0x0d88dee32a211b5b` |

Rendimiento final medido con `taskset -c 0,2 ./bench.sh --rom-only --rom /home/torrat/rescue-re/baselines/660/ref660.nds --rom-frames N --runs R` (mismo build release y entorno que la tabla homebrew; 5 rondas intercaladas para 120f, 3 rondas intercaladas para 1200f, mediana):

| Frames | Runs | Blood ms/frame | Rust ms/frame | Blood FPS | Rust FPS | Blood/Rust | Paridad |
|---:|---:|---:|---:|---:|---:|---:|---|
| 120 | 5 | 19.594 | 5.758 | 51.04 | 173.68 | **0.29x** | PASS |
| 1200 | 3 | 9.750 | 3.889 | 102.57 | 257.17 | **0.40x** | PASS |

La media de 120 frames incluía el arranque/boot de `ref660.nds`; a 1200 frames el coste se amortiza (Blood 9.750 ms/f, ~19% mejor que el snapshot provisional ~12.1 ms/f; Rust queda ~2.5x más rápido). Carga: escritorio activo (load average ≈1.94), rondas intercaladas.

### Notas de Blood `0.0.23`

- `dust_bench_cli/package.blood` declara `ffi: Ffi {}` además de `allow_ffi: true` en `dust_nx_jit` porque `provide { std.Unsafe }` lo requiere el compilador.
- `dust_wasm_bench/package.blood` mantiene `caps: []` y cero imports externos, pero declara `ffi: Ffi { symbols: ["bench_ds", "bench_ctr", "bench_nx"] }` porque Blood `0.0.23` exige listar símbolos de `@export`.
- `print_bench` vive en `dust_bench_cli` para que `dust_common`, `dust_ds`, `dust_ctr`, `dust_nx` y `dust_wasm_bench` mantengan `caps: []` puro.

## Resultados medidos de Fase 1 — histórico (`./bench.sh --runs 5`)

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

#### Optimización HeartGold / E2E WASM (2026-12-28)

- **HeartGold (`pokemon-heartfelt-gold.nds`)**: paridad exacta mantenida en `fb_hash`/`ram_hash`/`audio_hash` en frames 500/600/650/758 (p.ej. 600: `fb 0x44b146c475bf9dbb`, `audio 0x3c507c440c4c9167`), `blood test` 208/208 y `tools/verify_all.sh --frames 30` OK.
- **Cambios**: fast path de CPUs halted en el scheduler de 64 ciclos; cartucho pendiente por deadline en vez de single-step `rem=1`; eliminación de la caché de bloques ARM muerta (se conserva Thumb) y despacho directo de LDM/STM/LDR-STR a helpers; GPU3D con fast paths format2/3/4 + `w_buffering`, `persp` escalar con early-Z, `linear+w_buffering` rápido, caché de paleta por span, división exacta por denominador constante (mul+corrección), máscara de polígonos activos por scanline, radix sort estable de polígonos, limpieza/postproceso SIMD; fast path ARM de dataproc con registro desplazado por registro; WASM web compilado con `--opt 3 --lto full` en vez de `--opt z`.
- **Rendimiento medido** (móvil i5-6200U con carga de escritorio variable; usar rondas intercaladas): nativo HeartGold 600f ≈ **4.0–4.3 s (~5.7–6.0 ms/frame, ~165–175 FPS)**; WASM `--opt 3 --lto full` 600f **avg ≈10.5 ms**, **late_p50 ≈6 ms**, **late_p90 ≈19.7 ms** en ventanas 3D pesadas, con frames pesados alternos ~13–21 ms (media ≈16.7–17.5 ms; antes `--opt z`: late_p50 ≈9.6 ms, late_p90 ≈32 ms, avg ≈17–18 ms). `run_e2e_wasm_rom.mjs` sobre el bundle web `packages/wasm/web/dust_blood.wasm` verifica 5/5 ROMs + shell.
- **Descartado tras medir**: tablas globales de recíprocos, división f64 con corrección, cache top/bot por polígono, fast path 8bpp directo y fast paths inline adicionales LDR/STR/LDM/STM en el bucle principal (empeoraban WASM/nativo por presión de registros/code bloat).

#### Frontend desktop en Blood (2026-12-28)

- **Paquete**: `packages/desktop` (`dust_desktop`) usa un micro-shim C11 de SDL2 (`c/sdl2_shim.c`) y llama a `DsCore` en proceso (sin C ABI ni copia intermedia). Ventana `256x384 * scale` con `SDL_RenderSetLogicalSize`, textura streaming `SDL_PIXELFORMAT_ABGR8888`, teclado mapeado igual que el frontend Rust (`X=A, Z=B, S=X, A=Y, Q=L, W=R`, flechas/D-pad, `Enter/Shift`), táctil por ratón sobre la pantalla inferior, audio 32.768 kHz `AUDIO_S16SYS` por `SDL_QueueAudio`, hotkeys `Esc/F5/F2/F3/V/Espacio`, título con FPS y `--bench-frames N --no-audio --no-vsync`.
- **Modo benchmark**: `DESKTOP_BENCH backend=blood_sdl ... emu_ms_per_frame= present_ms_per_frame= wall_ms_per_frame= emu_p50_ns= emu_p99_ns= present_p50_ns= present_p99_ns= fb_hash= ram_hash= audio_hash= audio_samples=`. El frontend Rust añade `--bench-frames N` (presenta cada frame sin límite 60 Hz, renderers soft, input determinista `f % 8` y `DESKTOP_BENCH backend=rust_desktop ... wall_ms_per_frame=... fb_hash=...`); con `--features blood-core` + `DUST_BLOOD_CORE_LIB`/`DUST_BACKEND=blood` se obtiene la fila `rust_desktop_blood`.
- **Uso**:
  ```bash
  cd experiments/blood-dust
  BLOOD_TOOLCHAIN=local blood build dust_desktop.main --release --opt 3 --lto full -o target/dust-blood-desktop
  ./target/dust-blood-desktop --rom target/roms/homebrew_ds_3d.nds
  ./bench_desktop.sh --rom-homebrew --frames 30 --runs 3
  ./bench_desktop.sh --rom /ruta/pokemon-heartfelt-gold.nds --frames 120 --runs 1
  ```
- **Medición (2026-12-28, `--frames 30 --runs 3`, carga de escritorio variable)**: en `homebrew_ds_3d.nds` el desktop Blood hizo **4.125 ms/f** (emu 3.495 + present 0.660, **242 FPS**) vs Rust desktop **5.397 ms/f** (185 FPS) y Blood headless 3.461 ms/f; en 2D `homebrew_ds.nds` Blood desktop **3.784 ms/f** (264 FPS) vs Rust desktop 3.432 ms/f (291 FPS); `rust_desktop_blood` (mismo core Blood por C ABI dentro de winit+wgpu+imgui) 3.7–5.5 ms/f. En HeartGold cifrado (120f): Blood desktop **7.896 ms/f** (126.7 FPS, `fb_hash=0xecde54955e502325`) y Blood headless 7.460 ms/f, frente a `rust_desktop_blood` **13.949 ms/f** (71.7 FPS); el desktop Rust con core Rust falla al cargar el ROM cifrado (requiere BIOS/descifrado, como el oráculo headless).

### Migración desktop Blood-first (referencia arquitectónica: Switchblade; F0.0 completo, F0a en progreso)

Plan completo, matriz de paridad con `frontend/desktop` y riesgos:
[`docs/blood-desktop-migration.md`](../../docs/blood-desktop-migration.md).

- **Switchblade solo como inspiración:** se usa únicamente como referencia arquitectónica
  ([`anomalyco/switchblade`](https://github.com/anomalyco/switchblade): app Blood-first, host nativo
  delgado, servicios componibles/headless, packaging). **No se copia, vendoriza ni enlaza código de
  Switchblade.** Eliminados `vendor/switchblade/`, `tools/build_switchblade_host.sh` y
  `tools/check_switchblade_vendor.sh`; `workspace.blood` vuelve a `members: ["packages/*"]` con
  toolchain `"0.0.26"` (último release, commit `5e39bf1df33b6f948a10ad29dc8060682bf0233d`);
  `bench.sh` y `tools/verify_all.sh` comprueban `0.0.26`.
- **Pila desktop (`packages/`):** `desktop_ui` (`dust_desktop_ui`, entry `dust_desktop_ui.main`,
  binario `target/dust-desktop-ui`) usa el paquete oficial de primera parte Blood `ui` y `ui.tokens`
  vía `Dep { name: "ui", source: .Blood, allow_ffi: true, allow_callbacks: ["blood_ui_live_relayout_cb"] }`
  y `Dep { name: "ui.tokens", source: .Blood }`; `package.lock` fija ambos (y transitivos
  `abi`/`color`/`gpu`/`motion`/`ui.authority`/`ui.doc`/`ui.handoff`/`ui.render_plan`/`ui.tokens`) a
  `refs/tags/v0.0.26` commit `5e39bf1d...`; sin UI vendorizada en el repo (caché
  `~/.cache/blood/v1/pkgs/...`). Se eliminaron el host SDL2 propio (`c/host_sdl.c`) y la mini-UI
  propia (`src/ui.blood`, `FakeHost`/`UiView`); ahora usa la API oficial (`ui.Window.open(256,384,
  "Dust DS", ui.tokens.Theme.Dark, ui.SurfaceMode.Standard {})`, `ui.Scene.open<u32>`, `ui.App` con
  `DsView` dibujando `v.stack("root", ui.Box { Fill }, |mut v| { v.image("screen",
  ui.Size{256,384}, s.image) })`, `w.step_host(app, mut sh)`, `sh.present(mut w, kind,
  w.wants_frame())`). El framebuffer RGBA por frame se sube con `sh.replace_image(image,
  canvas.view_of(), cw, ch)`: el host Linux oficial 0.0.26 soporta imágenes subidas
  (`blood_ui_image`/`blood_linux_image`), pero `blood_ui_upload_external_pixels` sigue siendo stub y
  `CAP_EXTERNAL_TEX` no se anuncia en Linux 0.0.26; `replace_image` es la ruta soportada hasta que
  llegue soporte upstream de texturas externas Linux (gate F0a de 0 recreaciones de textura por
  frame, objetivo concreto de optimización). Input por `HostEvents` oficiales con `sh.poll_window`:
  `EV_QUIT`, `EV_KEY`/`EV_KEY_UP` (`ui.engine.mac_key(e.a)` + mapeo puro `button_for_key(ui.KeyIn)`
  a X/Z/S/A, Q/W, flechas, Enter, Tab; botones mantenidos por press/release), `EV_DOWN`/`EV_MOVE`/
  `EV_UP` con `(x*16,y*16)` mapeados a pantalla inferior DS por `touch_from_point` puro; `Esc` sale.
  Bucle principal en Blood: CLI (`--rom`, `--headless`, `--headless-frames N`, `--bench-frames N`,
  `--no-audio`, `--no-gamepad`), `DsCore` en proceso, input determinista para bench,
  `DESKTOP_UI_BENCH backend=blood_ui|blood_ui_headless`, merge interactivo teclado + gamepad `evdev`
  + táctil, audio ALSA vía `desktop_audio`, título con FPS y pacing 16.715 ms; 11 tests. El bucle
  interactivo usa **hilo de emulación + triple buffer** (`desktop_core`, 4 tests con hilo real);
  bench/headless siguen deterministas y monohilo. `DESKTOP_UI_BENCH` añade `wall_p50_ns`,
  `wall_p99_ns`, `target_interval_ns`, `on_target_frames`, `target_cadence_pct`. `desktop_audio` (ALSA S16 estéreo 32.768 kHz, ring 4096 + DRC + sleep; 4 tests Blood + humo C con
  PCM nulo OK) y `desktop_gamepad` (`evdev`/hotplug, ejes/botones/triggers/hat; 6 tests Blood +
  self-test C OK; sin gamepad físico probado) sin cambios de integración. Nuevos paquetes:
  `desktop_core` (triple buffer + worker + raw upload, 4 tests); `desktop_control` (JSON-RPC 2.0 por
  stdio y UDS `--socket`/`DUST_CONTROL_SOCKET`, métodos `reset`/`set_input`/`save_state`/`load_state`/
  `audio_hash`/`audio_samples`/`fb_hash`, 11 tests + smoke Python); `desktop_config` (config global/por
  juego, JSON, overrides, atómico; 10 tests); `desktop_saves` (slots, envelope `DSLS` v1, DSSV v8,
  batería; 8 tests); `desktop_hub` (Start Hub/Settings/Saves con `ui` oficial, tests headless;
  8 tests); `desktop_debug` (hexdump, CPU/ROM/VRAM/audio, desensamblador ARM básico; 10 tests);
  `desktop_gpu` (presentación 256×384 con escala/letterbox/rotación + tiles texturizados con blending
  y readback; test C OK; wrappers Blood compilan); `desktop_web` (3 tests) y WASM
  `dust_wasm_save_state`/`load_state` con E2E de savestate en los 5 ROMs; C ABI con batería DS y
  helpers de audio por core (`test_cabi` DS/3DS/Switch OK).
- **Verificado:** Blood **0.0.26** `blood check` OK, `blood test` **285/285 PASS**;
  `tools/verify_desktop_ui.sh` **PASS 5/5** hashes homebrew; `tools/verify_all.sh --frames 30` OK
  (paridad 5/5 homebrew, WASM E2E + savestate, shell E2E). Bench con ventana en `homebrew_ds_3d.nds`
  30f: `backend=blood_ui emu_ms_per_frame=2.987 present_ms_per_frame=2.035 wall_ms_per_frame=5.027
  fb_hash=0xbc52c854787b4034 on_target_frames=29 target_cadence_pct=96.67`; bench headless en
  `homebrew_ds.nds` 30f ≈2.82 ms/frame emu, `fb_hash=0xd441745aa1af2325`. El host Linux oficial de Blood `ui` requiere Clang 19+ (C23
  `#embed` en `pkg/ui/linux/shaders_wgsl.h`; Clang 18 falla), `wgpu-native` v29 y paquetes dev Linux
  Wayland/XCB/xkbcommon/FreeType/HarfBuzz/Fontconfig (y dbus/vulkan). La máquina local no tenía esos
  paquetes ni Clang 19, así que se verificó con un Clang 19 + sysroot+wrapper local en
  `/tmp/opencode/llvm/bin/wgpu-clang` (`BLOOD_CC`, `PKG_CONFIG_PATH` a `/tmp/opencode/sysroot/...`);
  `verify_desktop_ui.sh` y `verify_all.sh` autodetectan ese wrapper/sysroot si existe (exportan
  `BLOOD_CC`, `PKG_CONFIG_PATH`, `LIBRARY_PATH`/`LD_LIBRARY_PATH`); es setup del entorno, no código
  del repo. `verify_desktop_ui.sh` prefiere Blood 0.0.26 en `/tmp/opencode/bloodtc/...` o
  `BLOOD_026_BIN`, si no `blood` del `PATH`. Audio/gamepad interactivos no probados en hardware real.
  CI define `BLOOD_CC: clang-19`, instala `libasound2-dev libsdl2-dev clang clang-19 lld lld-19
  libharfbuzz-dev libfreetype-dev libfontconfig-dev libwayland-dev libxcb1-dev libxcb-randr0-dev
  libxkbcommon-dev libxkbcommon-x11-dev libdbus-1-dev libvulkan-dev wayland-protocols xvfb
  mesa-vulkan-drivers`, descarga `wgpu-native` v29.0.1.1 en `/usr/local` (`include/lib` +
  `ldconfig`), valida `bash -n tools/verify_desktop_ui.sh` y `bash -n
  tools/bench_desktop_ui.sh`, y añade el paso condicional `Build Blood desktop_ui frontend and
  headless smoke` (`dust_desktop_ui.main` release, `homebrew_ds_3d.nds --headless-frames 30`, grep
  `fb_hash=0xbc52c854787b4034`), seguido de `tools/bench_desktop_ui.sh --headless --frames 30
  --skip-build` (tabla Markdown + check de hashes, artefacto `target/desktop-ui-bench-report.md`)
  y un smoke con ventana bajo `xvfb-run -a` (`--frames 5`, `continue-on-error`, requiere
  Vulkan/lavapipe); sin pasos de Switchblade.
- **Benchmark desktop_ui:** `tools/bench_desktop_ui.sh` (`--headless`, `--rom`, `--frames`,
  `--runs`, `--skip-build`, `--output markdown|json`) parsea `DESKTOP_UI_BENCH` y emite tabla con
  `emu`/`present`/`wall` ms/f, p50/p99 y `fb_hash`; 5 ROMs homebrew a 30 frames comprueban los
  hashes conocidos (`0xd441745aa1af2325`..`0xbc52c854787b4034`).
- **Pendiente F0a/F0b:** p99 sostenido a 59.8261 Hz, verificación de 0 asignaciones/recreaciones por
  frame (hasta que upstream Blood Linux exponga texturas externas), soak de audio <30 ms / 0 underruns
  15–30 min, input-to-photon vs SDL2, y cablear config/saves/hub/debug/control dentro de la app
  `desktop_ui` + diálogos nativos.
- **Fases/gates:** F0b base producto Linux (Start Hub, config, saves/savestates, debug views); F1
  paridad DS + hosts macOS/Windows + bring-up 3DS/Switch; F2 control headless (UDS/MCP); F3 GPU
  `wgpu-native` (pixel-diff DS 2D/3D, SSIM + ≥90% FPS); F4 Android/WASM; F5 retirada de Rust
  (oráculo congelado en CI). Shim SDL2 (`packages/desktop`) se mantiene como fallback/benchmark
  hasta F5.
