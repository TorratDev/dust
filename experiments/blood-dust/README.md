# Blood vs Rust Benchmark Lab (`experiments/blood-dust`)

Laboratorio unificado para comparar **Blood `0.0.26`** frente a **Rust (`dust-rust-bench`)** en cargas de emulación de **DS**, **3DS** y **Switch**, validando paridad bit a bit mediante hashes **FNV-1a de 64 bits** en todos los workloads `tier=micro` y en los 5 ROMs DS homebrew (4 2D + 1 3D, `--rom-homebrew`), además de humo WebAssembly (`wasm32-unknown-unknown`) sin FFI y referencias Rust `tier=ref`.

## Cobertura DS actual

El núcleo DS de Blood (`packages/ds`) implementa un emulador headless con paridad verificada frente a Rust en los 5 ROMs homebrew deterministas (4 2D + 1 3D):

- **Memoria y VRAM**: mapeos reales `VRAMCNT` de todos los bancos VRAM **A–I** (BG/OBJ/paleta extendida/3D, con regiones de lectura/escritura y máscaras por banco) y layouts `WRAMCNT` 0–3 para shared WRAM 32 KiB + ARM7 private WRAM 64 KiB (`packages/ds/src/memory.blood`, `wram.blood`). Incluye I/O, DMA, timers, IRQ, IPC, Div/Sqrt y KEYINPUT.
- **2D**: renderizado Engine A y B en `gpu2d.blood`: BG0–3 en modos texto/afín/extendido/grande (modos 0–6), OBJ normal/afín/bitmap, ventanas, efectos de color/blend y brillo maestro, captura Engine A a VRAM (BG/OBJ + fuente 3D) y composición de la capa 3D.
- **3D real**: Geometry Engine GX y rasterizador software en `gpu3d*.blood` (`gpu3d.blood`, `gpu3d_io.blood`, `gpu3d_matrix.blood`, `gpu3d_geom.blood`, `gpu3d_raster.blood`): FIFO/registros GX, IRQ GX FIFO (bit 21 de IF9, con bloqueo de ack mientras la condición sigue activa), `SWAP_BUFFERS` diferido a VBlank, stacks de matrices, geometría/iluminación/clipping, rasterizado con profundidad, texturas 0–7, fog, toon, edge marking y rear-plane. `rust-bench` usa el `dust-soft-3d` real (no un stub), con paridad exacta en `homebrew_ds_3d.nds` y tests de paridad frente al soft-3d de Rust.
- **Audio/SPU**: mezclador DSP real de 16 canales (PCM8, PCM16, ADPCM, PSG wave/noise), captura de 2 unidades a RAM, avance por `step_cycles` a 32.768 kHz (`audio.blood`, `spu.blood`), alineado con el schedule de ciclos ARM7.
- **CPU y timing**: intérprete ARM946E-S (ARMv5TE) y ARM7TDMI (ARMv4T) en `arm_cpu.blood`, con Thumb, CP15, MPU, TCM, abortos (prefetch/data), hooks SWI/IRQ HLE, fastmem/caché de bloques y fast paths ARM/Thumb; `timings.blood` modela los ciclos reales de bus/fetch/datos/DMA/TCM/CP15 de ARM9 y ARM7, y `core.blood` usa un **planificador por eventos** a nivel de instrucción (VBlank/HBlank, audio, SPI/cartucho y DMA en límites de ciclo exactos). `arm9_interp.blood` contiene el ROM de benchmark ARMv5TE+Thumb.
- **BIOS HLE**: SWIs de ARM7/ARM9 (Div/Sqrt, CpuSet/FastSet, CRC16, IntrWait/VBlankIntrWait/Halt, tablas de sonido, LZ77, RL, Huffman, BitUnpack, diff-unfilter), retorno HLE de IRQ y vectores undefined (`bios_hle.blood`), con fast paths en los SWIs calientes.
- **Cartucho y periféricos**: Slot-1/ROMCTRL/AUXSPI, protocolo raw/KEY1/KEY2 con tabla KEY1 estándar integrada, descifrado/validación del secure area, padding lógico a potencia de 2, DMA DsSlot, backups EEPROM4K/FRAM/FLASH y timing (`cartridge.blood`); SPI, firmware flash, PMIC, TSC/touch, RTC bit-bang y AUDIO_WIFI_POWER (`spi_firmware.blood`), IPC ARM7/ARM9 y temporizadores/IRQ en `memory.blood`.
- **Savestates**: formato versionado (`DSSV` v8, añade `div_due`/`sqrt_due` para los deadlines de DIV/SQRT busy; v7 deja de cargar) para todos los subsistemas (`savestate.blood`); expuesto en C-ABI (`dust_core_save_state`/`dust_core_load_state`), en WASM (`dust_wasm_save_state`/`dust_wasm_load_state` two-phase más `dust_wasm_set_backup`/`backup_kind`/`battery_size`/`battery_read`/`battery_write` para batería DS) y por la shell web (`Export/Import State`, `Import/Download/Clear Battery` y drag-drop `.dstate`/`.sav`).
- **Tests**: **938 bloques `test`** en fuentes actuales del workspace (`ds` 176, `desktop_ui` 123, `desktop_hub` 105, `desktop_saves` 37, `desktop_console` 13, `desktop_gpu` 1, `desktop_control` 51, `desktop_dialogs` 24); `blood test` completo verificado: **938/938 passed** (listed/picked=938, executed=610, cached=328, failed=0, skipped=0, refused=0). Ver la sección de migración; `packages/ds`: CPU/MPU/TCM, VRAM/WRAM, GPU2D, GPU3D, audio/SPU, BIOS HLE, cartucho, SPI/firmware, savestates, timings y core; `packages/desktop`: CLI y schedule de input determinista; más los tests de boundary de audio, readback/escritura 16-bit de DMA, audio restart transitorio, DMA temporizado, DIV/SQRT busy/deadlines y GX FIFO IRQ/SWAP_BUFFERS; el resto de paquetes desktop se detalla en la sección de migración); `blood check --all-errors` OK, `blood lint` con 0 hallazgos en paquetes tocados/nuevos de la migración (`desktop_*`, `wasm`, `android`/`platform`) y 232 preexistentes en el resto del workspace (`ds` 162, `ctr` 28, `nx` 26, `desktop` legacy 13, `bench-cli` 1, `common` 1, `nx_jit` 1) y `tools/verify_all.sh --frames 30` **RESULT OK** (por defecto Blood-only: 11 filas, oráculo congelado + `desktop_gpu C test` + `desktop_gpu_integration C ABI + host shim` + E2E WASM/shell; la paridad legacy 5/5 ROMs homebrew vs Rust solo se añade con `--rust-parity`/`DUST_VERIFY_RUST=1`).

### Limitaciones actuales del núcleo DS

- **ROM comercial cifrado inicial**: `pokemon-heartfelt-gold.nds` (KEY1, sin BIOS externa) arranca y muestra la intro 2D/3D; en frames 500/600/650/700/758 `fb_hash` y `audio_hash` coinciden exactamente con Rust, mientras la Main RAM conserva diferencias menores (5–14 bytes, p. ej. `0x021d4400` y `0x021e17c8..cb`). Queda pendiente la paridad RAM total y el barrido completo frame a frame de ROMs comerciales.
- `0x04100010` solo hace *peek* en `ds_mem_read32` inmutable; la lectura que consume y avanza el data-port existe aparte en `ds_mem_read_cart_data32`.
- **Backups automáticos por game code**: `DsCore.from_bytes` usa `ds_cart_new_auto()`→`ds_cart_detect_backup()`, que lee el game code en `0xC..0xF` y lo busca en la tabla `game_db` embebida (sin heurística por bytes de header); desconocidos/homebrew y NAND quedan en `NONE`. EEPROM/FRAM/FLASH también pueden fijarse explícitamente vía `set_backup`/`ds_cart_new_with_save`.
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
- `packages/wasm/`: `dust_wasm` — bundle WASM cero imports con `dust_wasm_create/set_input/run_frame/reset/destroy`, `main_ram`, savestates (`save_state`/`load_state`) y batería DS (`set_backup`/`backup_kind`/`battery_size`/`battery_read`/`battery_write`); `run_e2e_wasm.mjs` (60 frames DS/3DS/Switch + ciclo de handles + savestate/batería ABI) y `run_e2e_wasm_rom.mjs` (5 ROMs DS homebrew + shell web con drag-drop/screenshot/batería/PWA) en Node 22; `web/` incluye shell PWA (`sw.js` caché `dust-blood-v6`, botones Install App/Update & Reload), `server.py` (dev server local sin COOP/COEP, `no-store`, MIME correctos), `check_static.py` (11 grupos estáticos) y `tests/test_browser.mjs` (E2E navegador real zero-dependency Node 22 vía raw CDP sobre Brave/Chrome/Chromium; `DUST_BROWSER_BIN`, `SKIP` si no hay navegador salvo `DUST_REQUIRE_BROWSER=1`, lee CDP de `DevToolsActivePort` con fallback a stderr, limpia navegador/servidor/temporales en SIGINT/SIGTERM y exige captura `dust-homebrew_ds-*`; CI lo ejecuta tras los E2E Node WASM cuando Blood está disponible con `browser-actions/setup-chrome@v1` y `DUST_REQUIRE_BROWSER=1`; YAML/run blocks validados localmente, Actions no ejecutadas localmente). `app.js` acota `audioCtx.resume()` a 250 ms con timer limpiado en `finally`; si sigue suspendido tras la carrera instala listeners persistentes de gesto (`pointerdown`/`keydown`/`touchstart`, scope de contexto, resume deduplicado por contexto, limpieza de timers, reintento entre gestos con espera acotada de 500 ms y tokens de intento para que una promesa pendiente no bloquee gestos futuros, listeners retirados al pasar a running/reemplazo de contexto/fallo de `addModule`, reset/freeCore del core conservan el contexto de audio y los listeners para replay, sin rearme en cargas repetidas de ROM), y si falla `addModule`/worklet resetea `audioCtx`/`audioNode` y cierra el contexto fallido para permitir reintento. `test_browser.mjs` stubea `AudioContext`/`AudioWorkletNode` suspendidos y comprueba resume inicial acotado, no rearme en carga repetida, alta/baja real de listeners de gesto, reintento tras timeout pendiente de 500 ms, fallback tras rechazo y cierre/reset/reintento ante fallo de `addModule`; el autoplay real con gesto en Safari/Firefox sigue manual/sin verificar.
- `tools/gen_homebrew_roms.py`: genera ROMs homebrew deterministas en `target/roms/` (`homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`, `homebrew_ds_affine.nds`, `homebrew_ds_3d.nds`, `homebrew_3ds.3dsx`, `homebrew_nx.nro`).
- `tools/compare_roms.py`: ejecuta ambos harness nativos sobre un ROM DS y compara `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples` (y `console`/`name`/`frames`/`state_hash` con `--require-all`).
- `tools/verify_all.sh`: verificación integral Blood-only por defecto (typecheck + tests + oráculo congelado + checks C `desktop_gpu`/`desktop_gpu_integration` + E2E WASM; no compila ni invoca Rust; resumen de 11 filas sin `--skip-*`). La paridad legacy de 5 ROMs contra Rust es opt-in con `--rust-parity` (o `DUST_VERIFY_RUST=1`). Admite `--skip-wasm`, `--skip-oracle`, `--frames N`, `--quick` (fuerza `SKIP_WASM=1`/`SKIP_ORACLE=1` y 5 frames por defecto; un `--frames` explícito sobrescribe los frames, y `--skip-wasm`/`--skip-oracle` son omisiones redundantes, no cambios de frames; el oráculo congelado solo corre a 30 frames).
- `rust-bench/`: crate Rust standalone con `dust-core`, `dust-soft-2d-base`, `dust-soft-3d`, `dust-3ds`, `pica200-wgpu`, `dust-switch`, `maxwell-gpu`, `emu-api` y `horizon-hle`; su binario `--rom <nds> --frames N` emite el mismo `ROM_RESULT` y usa el rasterizador `dust-soft-3d` real para el ROM 3D.
- `bench_desktop.sh`: comparativa intercalada de frontends desktop con tabla Markdown, hashes `fb_hash` y métricas `emu`/`present`/`wall` ms/frame, `p50`/`p99` y FPS. Por defecto es Blood-only (`blood_desktop` + `blood_headless`); `--with-rust` (o `BENCH_WITH_RUST=1`) añade `rust_desktop`, `rust_desktop_blood` y `rust_headless` usando binarios Rust precompilados (no los compila; falla si faltan), y `--skip-rust-desktop` es alias del default Blood-only. Soporta `--rom`, `--rom-homebrew`, `--frames`, `--runs` y `--dummy-sdl`. Exige Blood `0.0.26` exacta con el mismo resolver que `bench.sh`/`verify_all.sh` (`BLOOD_026_BIN` → `blood` en `PATH` → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` → `~/.blood/bin/blood`; falla si solo hay otra versión; canonicaliza rutas con fallback portable y exporta `BLOOD_STD_STORE` canónico al resolver la toolchain local salvo override del llamador; un `BLOOD_026_BIN` relativo se ancla al cwd del llamador antes de cambiar al directorio del experimento).
- `bench.sh`: benchmark legacy Blood vs Rust; requiere `--with-rust` (o `BENCH_WITH_RUST=1`) y sin él sale con error remitiendo a `tools/verify_oracle.sh` / `tools/bench_desktop_ui.sh`. Con opt-in compila Blood nativo (`BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full`), Blood WASM completo (`--opt 3 --lto full`), Rust (`RUSTFLAGS="-C target-cpu=x86-64-v3" --release`), mide `check`, tamaños y ejecuta `--verify` + `report.py`. Con `--rom <path.nds>` ejecuta `N` rondas intercaladas Blood vs Rust sobre un ROM DS real, valida paridad con `tools/compare_roms.py` y emite la tabla `ROM_RESULT` vía `report.py`; `--rom-frames N` fija los frames por ronda (default 30), `--rom-only` omite la suite micro/e2e y `--rom-homebrew` (alias `--rom-all`) compara los 5 ROMs DS homebrew (4 2D + 3D) en un único informe.
- `report.py`: ejecuta `N` rondas intercaladas con `os.wait4`, verifica igualdad exacta FNV-1a (código de salida `2` si hay cualquier discrepancia) y emite tablas Markdown + scorecard **Go/No-Go**. También agrega múltiples salidas `ROM_RESULT` (`--rom-blood-out`/`--rom-rust-out` o `--rom-manifest`) y emite la tabla Blood vs Rust (ms/frame, FPS, speedup y paridad).

## Inicio rápido

```bash
cd experiments/blood-dust

# Suite legacy Blood vs Rust (opt-in), 5 rondas intercaladas + humo WASM en Node 22
./bench.sh --with-rust

# Solo una consola y más rondas, omitiendo WASM
./bench.sh --with-rust --suite ds --runs 7 --skip-wasm

# Comparación Blood vs Rust sobre un ROM DS real (30 frames, solo ROM)
./bench.sh --with-rust --rom-only --rom /ruta/juego.nds --rom-frames 30 --runs 3

# Comparación Blood vs Rust sobre los 5 ROMs DS homebrew (4 2D + 3D, 30 frames, 1 ronda)
./bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 1
# (--rom-all es alias de --rom-homebrew; también acepta BENCH_WITH_RUST=1)

# Paridad directa de un ROM y verificación integral (check/tests/oráculo/WASM)
python3 tools/compare_roms.py --require-all --frames 30 target/roms/homebrew_ds.nds
tools/verify_all.sh
tools/verify_all.sh --quick          # 5 frames, sin WASM ni oráculo (Blood-only)
tools/verify_all.sh --rust-parity    # legacy: añade build/paridad 5 ROMs vs Rust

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

`run_e2e_wasm.mjs` comprueba cero imports WASM, checksums de 60 frames para `ds`/`ctr`/`nx` y el ciclo de vida de handles. `run_e2e_wasm_rom.mjs` ejecuta 30 frames con entradas sobre los ROMs DS configurados en `target/roms` (o `DUST_ROMS_DIR`) y valida `fb_hash`, `audio_hash`, `audio_samples`, audio silencioso, colores del framebuffer y `ram_hash` vía la exportación `dust_wasm_main_ram(handle: u64, out: [u8]) -> i32` (devuelve bytes copiados de la Main RAM DS; `ram_checked=1`). También arranca `packages/wasm/web/app.js` en una VM Node con stubs DOM/WebGL sobre `homebrew_ds_bg4.nds` y verifica textura 256×384, input/pausa/reset, savestate/export/import, batería (`.sav` import/download/clear), drag-drop (ROM/`.dstate`/`.sav` con rechazos), screenshot PNG (`toBlob`/`toDataURL`, `preserveDrawingBuffer`), PWA install/update con botones `Install App`/`Update & Reload` (`beforeinstallprompt`/`appinstalled`, `updatefound`/`SKIP_WAITING`/`controllerchange`) y `classifyDroppedFile`; sin `dust_wasm_main_ram`, el script emite `RAM_CHECK skipped=1`. La shell/PWA (manifest, iconos, SW/caché `dust-blood-v6`, referencias/controles/install-update) se valida offline con `python3 packages/wasm/web/check_static.py` (11 grupos); `server.py` es el dev server local (`--port`, MIME correctos, `no-store`, sin COOP/COEP). El E2E de navegador real `node packages/wasm/web/tests/test_browser.mjs` (integrado en `tools/verify_web.sh` tras `test_server.py`) levanta shell/servidor/perfil temporales en Brave/Chrome/Chromium y valida service worker, caché y todos los assets precacheados, manifest/installability, reload offline con el servidor detenido, carga de ROM vía `DataTransfer`, frames, save/load, descarga PNG (nombre `dust-homebrew_ds-*` verificado), limpieza en SIGINT/SIGTERM (`DevToolsActivePort` con fallback a stderr) y ausencia de excepciones no capturadas. En CI, tras los E2E Node WASM y condicionado a Blood disponible, `Setup Chrome for WASM browser CDP E2E` (`browser-actions/setup-chrome@v1`, `install-dependencies: true`) + `Run Blood WASM browser CDP E2E` ejecutan `DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm target/roms/homebrew_ds.nds` desde `experiments/blood-dust` con `DUST_BROWSER_BIN` del output `chrome-path`; YAML/run blocks validados localmente, Actions no ejecutadas localmente. El ROM 3D también se cubre en la paridad nativa Blood vs Rust (`bench.sh --with-rust --rom-homebrew` y `tools/verify_all.sh --rust-parity`).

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

- **Paridad real 5/5**: `taskset -c 0,2 ./bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 5` y `tools/verify_all.sh --rust-parity` verifican `MATCH` exacto en `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples`, `console`, `name`, `frames` y `state_hash` para los 5 ROMs (4 2D + 3D), comparando Blood contra el `dust-soft-3d` real de `rust-bench`.
- **Método**: `taskset -c 0,2 ./bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 5` (5 rondas intercaladas Blood/Rust, mediana), Blood `BLOOD_CPU=x86-64-v3 blood build dust_bench_cli.main --release --opt 3 --lto full`, Rust `RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release`. Entorno: i5-6200U @ 2.30 GHz (4 vCPU / 2 núcleos físicos), 7.6 GiB, Linux Mint 22.3 / kernel 7.0.0-56-generic, `blood 0.0.25` local (en esa medición `workspace.blood` estaba fijado a `0.0.23` con `BLOOD_TOOLCHAIN=local`; el workspace actual usa `0.0.26`), `rustc 1.99.1`, `clang/lld 18.1.3`, `node v22.23.2`. **Carga:** escritorio activo (load average ≈1.94 durante la medición: opencode/Xorg/brave); rondas intercaladas para compensar. Binarios verificados por sha256 (`dust-blood-bench` `911fff8b…`, `dust-rust-bench` `108398db…`).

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

Rendimiento final medido con `taskset -c 0,2 ./bench.sh --with-rust --rom-only --rom /ruta/ref660.nds --rom-frames N --runs R` (mismo build release y entorno que la tabla homebrew; 5 rondas intercaladas para 120f, 3 rondas intercaladas para 1200f, mediana):

| Frames | Runs | Blood ms/frame | Rust ms/frame | Blood FPS | Rust FPS | Blood/Rust | Paridad |
|---:|---:|---:|---:|---:|---:|---:|---|
| 120 | 5 | 19.594 | 5.758 | 51.04 | 173.68 | **0.29x** | PASS |
| 1200 | 3 | 9.750 | 3.889 | 102.57 | 257.17 | **0.40x** | PASS |

La media de 120 frames incluía el arranque/boot de `ref660.nds`; a 1200 frames el coste se amortiza (Blood 9.750 ms/f, ~19% mejor que el snapshot provisional ~12.1 ms/f; Rust queda ~2.5x más rápido). Carga: escritorio activo (load average ≈1.94), rondas intercaladas.

### Notas históricas de Blood `0.0.23`

Estas notas corresponden a la versión `0.0.23`; el workspace actual usa `0.0.26` (ver sección de migración).

- `dust_bench_cli/package.blood` declara `ffi: Ffi {}` además de `allow_ffi: true` en `dust_nx_jit` porque `provide { std.Unsafe }` lo requiere el compilador.
- `dust_wasm_bench/package.blood` mantiene `caps: []` y cero imports externos, pero declara `ffi: Ffi { symbols: ["bench_ds", "bench_ctr", "bench_nx"] }` porque Blood `0.0.23` exige listar símbolos de `@export`.
- `print_bench` vive en `dust_bench_cli` para que `dust_common`, `dust_ds`, `dust_ctr`, `dust_nx` y `dust_wasm_bench` mantengan `caps: []` puro.

## Resultados medidos de Fase 1 — histórico (`./bench.sh --with-rust --runs 5`)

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

- **HeartGold (`pokemon-heartfelt-gold.nds`)**: paridad exacta mantenida en `fb_hash`/`ram_hash`/`audio_hash` en frames 500/600/650/758 (p.ej. 600: `fb 0x44b146c475bf9dbb`, `audio 0x3c507c440c4c9167`), `blood test` 208/208 en esa fecha y `tools/verify_all.sh --frames 30` OK.
- **Cambios**: fast path de CPUs halted en el scheduler de 64 ciclos; cartucho pendiente por deadline en vez de single-step `rem=1`; eliminación de la caché de bloques ARM muerta (se conserva Thumb) y despacho directo de LDM/STM/LDR-STR a helpers; GPU3D con fast paths format2/3/4 + `w_buffering`, `persp` escalar con early-Z, `linear+w_buffering` rápido, caché de paleta por span, división exacta por denominador constante (mul+corrección), máscara de polígonos activos por scanline, radix sort estable de polígonos, limpieza/postproceso SIMD; fast path ARM de dataproc con registro desplazado por registro; WASM web compilado entonces con `--opt 3 --lto full` en vez de `--opt z` (histórico; el build actual también usa `--opt 3 --lto full`).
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
  ./bench_desktop.sh --rom-homebrew --frames 30 --runs 3   # Blood-only por defecto; --with-rust añade Rust precompilado (falla si faltan binarios)
  ./bench_desktop.sh --rom /ruta/pokemon-heartfelt-gold.nds --frames 120 --runs 1
  ```
- **Medición (2026-12-28, `--frames 30 --runs 3`, carga de escritorio variable)**: en `homebrew_ds_3d.nds` el desktop Blood hizo **4.125 ms/f** (emu 3.495 + present 0.660, **242 FPS**) vs Rust desktop **5.397 ms/f** (185 FPS) y Blood headless 3.461 ms/f; en 2D `homebrew_ds.nds` Blood desktop **3.784 ms/f** (264 FPS) vs Rust desktop 3.432 ms/f (291 FPS); `rust_desktop_blood` (mismo core Blood por C ABI dentro de winit+wgpu+imgui) 3.7–5.5 ms/f. En HeartGold cifrado (120f): Blood desktop **7.896 ms/f** (126.7 FPS, `fb_hash=0xecde54955e502325`) y Blood headless 7.460 ms/f, frente a `rust_desktop_blood` **13.949 ms/f** (71.7 FPS); el desktop Rust con core Rust falla al cargar el ROM cifrado (requiere BIOS/descifrado, como el oráculo headless).

### Migración desktop Blood-first (F0.0 completo; F0a/F0b ampliamente completos en Linux; F1–F4 en progreso; F5 iniciada: default Blood-only / Rust opt-in, oráculo congelado)

Plan completo, matriz de paridad con `frontend/desktop` y riesgos:
[`docs/blood-desktop-migration.md`](../../docs/blood-desktop-migration.md). Índice de paquetes y estado por
paquete: [`packages/README.md`](packages/README.md).

- **Switchblade solo como inspiración:** se usa únicamente como referencia arquitectónica
  ([`anomalyco/switchblade`](https://github.com/anomalyco/switchblade): app Blood-first, host nativo
  delgado, servicios componibles/headless, packaging). **No se copia, vendoriza ni enlaza código de
  Switchblade.** `workspace.blood` usa `members: ["packages/*"]` y fija solo la toolchain `"0.0.26"`;
  `bench.sh`, `bench_desktop.sh` y `tools/verify_all.sh` exigen `0.0.26` exacta (resuelven en orden
  `BLOOD_026_BIN` → `blood` en `PATH` → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` →
  `~/.blood/bin/blood`, fallan si solo hay otra versión, canonicalizan las rutas con fallback portable
  —un `BLOOD_026_BIN` relativo se ancla al cwd del llamador en `bench_desktop.sh`/`verify_all.sh`
  antes de entrar al directorio del experimento— y exportan `BLOOD_STD_STORE` canónico al resolver la
  toolchain local `0.0.26` salvo override del llamador),
  y CI lo cachea/verifica (clave `blood-toolchain-0.0.26-...`, `BLOOD_TOOLCHAIN=local` a nivel job, `BLOOD_CC=clang-19` solo por paso en typecheck/tests, build `desktop_ui` y `ci_checks`; paso `Verify Blood toolchain version` que falla si `blood --version` no es `0.0.26`).
- **UI (`desktop_ui`):** `dust_desktop_ui` usa los paquetes oficiales de primera parte Blood `ui` y
  `ui.tokens` (`source: .Blood`), fijados en `package.lock` a `refs/tags/v0.0.26` y commit
  `5e39bf1df33b6f948a10ad29dc8060682bf0233d` (sin UI vendorizada): `ui.Window.open`,
  `ui.Scene.open<u32>`, `ui.App` (`DsView`), `w.step_host`, `sh.present`, `sh.replace_image` (el host
  Linux 0.0.26 aún no anuncia `CAP_EXTERNAL_TEX` ni implementa texturas externas; `replace_image`
  recrea textura), `sh.poll_window` con `HostEvents` (teclado/táctil, `Esc`). Bucle interactivo con
  hilo de emulación + triple buffer (`desktop_core`) e input por mutex. **123 tests** en `src/tests.blood`
  (conteo actual; puede crecer con trabajo en curso): CLI
  (`--rom`, `--console auto|ds|3ds|switch`, `--headless`, `--headless-frames`, `--bench-frames`,
  `--config`, `--log`, `--screenshot-dir`, `--diagnostics`, `--no-audio`, `--no-gamepad`), config
  runtime persistida, log con sink, input remapeable/hotkeys, diálogos de ROM/carpeta
  (`desktop_dialogs`), Start Hub/Settings/Saves/Debug/Firmware
  (`desktop_hub`), recents/scan (`desktop_recents`), firmware discovery (`desktop_firmware`), slots
  quick/1..9 con previews v2 comprimidas y metadata (`desktop_saves`), batería DS (detección de
  backup, sidecar, autosave y flush final), capturas **F12** PNG (`--screenshot-dir`, fallback
  `desktop_png`) e informe **`--diagnostics <path>`** JSON redactado con sistema/runtime/config/pacing/
  resumen de log (escritura atómica).
  **Multiconsola en progreso:** 3DS/Switch ya tienen selector explícito/autodetección, loop software
  interactivo, headless y bench, capturas F12, `--diagnostics`, logging de consola interactiva
  (`LogBuffer` con líneas config/rom/window/`ui: exit`, flush a `--log` y resumen de log en
  diagnostics) y audio interactivo vía `desktop_audio` abierto al sample rate del core (DS 32768,
  3DS 32728, Switch 48000; ajuste DC/gain de DS solo en DS), con volumen/mute/`audio.enabled`/
  `--no-audio`, `session.audio_samples` encolados tras step, `audio_stats` solo capturado con
  métricas de diagnostics/soak (`--diagnostics`/`--soak-seconds`; vacío en interactivo normal) antes
  de cerrar y cierre limpio; los bindings de teclado usan la config runtime cargada (`input.keyboard`) también en
  consolas. Quick save/load F5/F9 usa slots genéricos vía `CoreSession`+`desktop_saves` para
  DS/3DS/Switch (con preview). El overlay Hub de `desktop_hub` (Hub/recents/Settings/Saves
  gestionados/Log/Firmware) funciona también en sesiones 3DS/Switch: Settings persiste config y
  reabre audio al sample rate de la consola, Saves gestionados guardan/cargan/borran slots genéricos
  con `CoreSession`+`desktop_saves` y guard `rom_hash`, y el overlay Log está cableado al `LogBuffer`
  con `sync_hub_log` (filtros/niveles/búsqueda/navegación; comparte buffer con `--diagnostics`); la
  entrada de texto del Log no colisiona con hotkeys de emulación y el audio se pausa mientras el Hub
  está abierto y reanuda al cerrarlo. La sesión de consola siembra el ROM activo en recents con
  digest/consola para que los slots gestionados infieran la consola aunque el ROM se abra directo por
  ruta. Debug sigue siendo solo DS (`debug_supported=false` lo oculta e ignora `OpenDebug` en
  consolas) y `launch_supported=false` deshabilita/gatea Launch en el Hub (botón deshabilitado,
  `Activate`/`LaunchRom` ignorados, no-op registrado en sesiones de consola). `desktop_dialogs` está
  cableado (diálogo de ROM y selección de carpeta); presencia Discord opcional cableada en el bucle
  DS y en las sesiones multi-consola (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`,
  tests con transporte falso, sin probar contra Discord real); `desktop_cli` y `desktop_control` no están cableados en la app;
  hotkeys fast-forward/reset/escala/fullscreen/vsync son no-op. Audio/gamepad interactivos no
  probados en hardware real.
- **Servicios y paquetes propios (`packages/`):**
  - `desktop_core` (worker/triple buffer/upload raw; 11 tests, incluidos estrés/concurrencia con
    hilo real; flake resuelto: timing del test 1.5 s→guard 10 s, sin carrera; 20 iteraciones limpias),
    `desktop_audio` (ALSA S16 configurable al sample rate pedido —32768 DS, 32728 3DS, 48000 Switch
    en `desktop_ui`; ajuste DC/gain solo DS—, capacidad de ring sample_rate/8 acotada a [1024, 32768]
    frames (32768→4096, 32728→4091, 48000→6000; `RING_CAPACITY_FRAMES=4096` es del modelo Blood, no
    del backend ALSA) + DRC, volumen/mute/stats/pause/ff, sync pacing
    puro en Linux; macOS/Windows enlazan `c/desktop_audio_null.c`: open con error y UI muteada, sin
    sonido hasta backends nativos CoreAudio/WASAPI; 10 tests + humo C), `desktop_gamepad`
    (`evdev`/hotplug en Linux; macOS/Windows enlazan `c/gamepad_null.c`: open 0 sin dispositivos;
    6 tests + self-test), `desktop_input` (bindings/remap/chords/gamepad/router; 14 tests).
  - `desktop_config` (secciones, overrides, clamping, JSON versionado, XDG, recuperación con backup,
    store/resolve de overrides por juego testeado en el paquete pero aún sin llamar desde
    `desktop_ui`/`desktop_hub` ni UI; 32 tests; cargada en DS/3DS/Switch para startup/logging/
    diagnostics y bindings de teclado; Settings UI/hub funciona en todas las consolas y persiste
    config/reabre audio al sample rate de consola), `desktop_saves` (slots quick/1..9, `DSLS` v1/v2, DSSV v8,
    batería, previews PNG v2 comprimidas; 37 tests; quick save/load F5/F9 y slots gestionados del Hub
    genéricos para DS/3DS/Switch vía `CoreSession` en `desktop_ui`), `desktop_hub` (Start Hub recents+búsqueda/scan
    con metadata/digest/consola por consola, Settings, Saves metadata/previews con resolución de
    consola de slots y labels de preview, Debug, Firmware, overlay Log, a11y/snapshots,
    `save_generic_slot_with_preview`, `debug_supported`/`launch_supported` para consolas (Debug
    oculto/ignorado y Launch deshabilitado/gateado con botón deshabilitado/`Activate`/`LaunchRom`
    ignorados; slots infieren consola desde recents sembrados); 105 tests headless; layout de
    acciones en grid de 2/3 columnas a 256x384/400x480 y fila a 1280x720),
    `desktop_debug` (ARM+Thumb disasm, snapshots CPU/ROM/VRAM/audio, hexdump virtual,
    edición memoria/registros; 36 tests), `desktop_log` (buffer/sink + `LogViewer`; 23 tests),
    `desktop_diagnostics` (informe puro con redacción/JSON atómico; 20 tests; usado por
    `desktop_ui --diagnostics`), `desktop_recents` (scan/persistencia/XDG/merge; 31 tests),
    `desktop_firmware` (discovery/validación; 10 tests; loader del core pendiente), `desktop_png`
    (PNG puro con deflate comprimido fixed-Huffman + fallback stored; 18 tests).
  - `desktop_gdb` (RSP TCP/stdio, GDB 15 handshake, target.xml/vCont/no-ack, step/breakpoints;
    24 tests + `tests/smoke.py`), `desktop_dialogs` (builders/parsers + `ProcessRunner`/`FakeRunner`
    para zenity/kdialog/osascript/PowerShell con timeout y proceso Linux real; 24 tests; cableado en
    `desktop_ui` para diálogo de ROM y selección de carpeta; `host_env` fallback a `std.os.target`
    sin `OS`/`OSTYPE`),
    `desktop_cli` (modelo CLI/env puro `DUST_*` con `--diagnostics`/`DUST_DIAGNOSTICS` y paridad
    con `desktop_ui`; 37 tests; sin cablear), `desktop_presence`
    (protocolo Discord IPC; 15 tests) + `desktop_presence_ipc` (shim UDS `c/discord_ipc.c` en
    Linux/macOS y `c/discord_ipc_null.c` en Windows + `Connection`/`PresenceService`/
    `PresenceRunner` con retry/backoff/ping; 18 tests + smoke C; cableado
    opcional en `desktop_ui` con transporte falso, sin probar con Discord real).
  - `desktop_console` + `desktop_console_ui` (sesión DS/3DS/Switch software headless con
    `audio_sample_rate` 32768/32728/48000 y `rom_hash` determinista + adaptador `ui`; 13 + 7 tests;
    usado por `desktop_ui` para 3DS/Switch), `desktop_control` (JSON-RPC 2.0
    stdio/UDS/MCP/HTTP/SSE, screenshot PPM/PNG, edición memoria/registros, `cpu_state`, `disasm`
    ARM/Thumb/auto; body HTTP 16 MiB con 413 temprano si `Content-Length` >16 MiB (longitud declarada
    retenida como centinela), cabecera 64 KiB con 431 si el fin supera 64 KiB (65536/65537 exactos
    probados), `finish` acotado en respuestas tempranas (`shutdown` write + drena body declarado, tope
    <= `MAX_HTTP_DRAIN_BYTES` (16 MiB+1), 250 ms timeout) para que el 413 en cola llegue al cliente, `LineFramer.take_final` pela CR final,
    `LineFramer` limita cada línea a `MAX_LINE_BYTES` 16 MiB (exactos aceptados; exceso rechazado con buffer limpiado y flag `overflow`), stdio lee con scratch acotado de 4096 B (igual que UDS) y el exceso devuelve JSON-RPC parse error `-32700` cerrando stdio/la conexión limpiamente (el proceso stdio sale 0; el daemon UDS sigue sirviendo conexiones posteriores); en UDS, tras la respuesta `-32700`, `dust_uds_finish` hace `shutdown(SHUT_WR)` + drenado/descarte acotado (newline/EOF/16 MiB/deadline monotónica 250 ms) antes de `uds_close` para que el peer reciba respuesta/EOF sin `ECONNRESET`, y el smoke prueba 20 conexiones overflow + una conexión sin newline estancada con timeout acotado (10/10 ejecuciones sin resets; shortcut: seguir escribiendo más allá del tope/timeout puede resetear),
    `MAX_STATE_BYTES` 544 MiB, `save_state` sin `path` (~10 MB base64) sigue soportado y smoke HTTP con
    `save_state` sin `path`/`load_state` inline DS + body completo 16 MiB+1 413 y daemon sano; 51 tests + smoke Python
    real), `desktop_control_client` (JSON-RPC/MCP/HTTP/SSE
    puro; 22 tests), `desktop_control_client_ipc` (shim C11 UDS/TCP + adaptadores; timeout 30 s,
    `send` `ERR_SOCKET`/`ERR_CLOSED` intenta un `recv_http` para exponer 413 en cola; 11 tests + C smoke
    con servidores falsos; E2E real UDS/HTTP con `desktop_control_cli` contra el daemon vía
    `packages/desktop_control_cli/tests/smoke.py` en `ci_checks.sh`), `desktop_control_cli` (CLI
    one-shot socket/HTTP con comandos de sesión/debug y salida JSON; 9 tests).
  - `desktop_gpu` (F3): prototipos C11 `wgpu-native` v29 headless 2D/3D con referencia CPU y
    pixel-diff (**310 checks PASS de núcleo GPU** en `build.sh`); host shim expuesto a
    declaraciones/wrappers FFI de Blood (`dust_gpu_host_*` con guard puro de longitud de slice
    fuente, 1 test VM); standalone, **no enlazado en `desktop_ui`**. `desktop_gpu_integration`:
    gate real C ABI + present path, **5/5 ROMs homebrew, 160 casos pixel-exactos + 5 checks de
    hash a 1x + 49 checks del host shim (30 positivos + 19 rechazos)**. Bloqueo de cableado
    runtime: el host shim renderiza offscreen con readback CPU; el host Linux oficial de Blood
    `ui` 0.0.26 no anuncia `CAP_EXTERNAL_TEX`, deja los uploads de texturas externas como stubs y
    recrea textura en cada upload de imagen raw. Un present zero-copy/zero-recreate real queda
    bloqueado upstream (`ui` Linux: texturas externas/shared-device/textura reutilizada + API
    same-device en `desktop_gpu`); `desktop_ui` sigue con upload software de UI. Un opt-in
    interino por roundtrip CPU añadiría un segundo dispositivo WGPU/readback y seguiría recreando
    texturas UI, así que no se adopta.
  - `desktop_web` (contrato shell/input/savestate; 19 tests) + WASM `dust_wasm_save_state/load_state`/
    `main_ram`/batería DS (`set_backup`/`backup_kind`/`battery_size`/`battery_read`/`battery_write`)
    y shell JS con gamepad/táctil en pantalla, savestate/drag-drop `.dstate`/`.sav`/ROM, controles
    de batería (import/export/clear), Screenshot PNG (`toBlob`/`toDataURL`, `preserveDrawingBuffer`),
    `server.py` local, live region y PWA offline (`manifest.webmanifest`, `sw.js` caché
    `dust-blood-v6`, botones Install App/Update & Reload; E2E 5 ROMs `SAVESTATE_E2E ok=1`/`battery=1`,
    cero imports) + `packages/wasm/web/check_static.py` (11 grupos en CI); `android_jni` (shim JNI +
    Kotlin `NativeCore.kt`, stub tests host OK); `platform/android` skeleton
    (SurfaceView/EmulatorHost/AudioTrack, touch 12-bit, overlay de estado, quick save/load, botón
    `Shot`/capturas PNG en `filesDir/screenshots`, recursos Android clásicos/iconos adaptativos y
    persistencia app-private de savestates/battery; `check_static.py` 12/12 en CI) + driver
    `build_apk.sh` (`--help`, parseo estricto, `--check` prereq offline solo hosts Linux
    x86_64/macOS arm64/x86_64 con Windows rechazado limpiamente; tokens release exactos: Blood
    0.0.26 incluso con `BLOOD_TOOLCHAIN=local`, JDK 17+ y Gradle 8.9+ para AGP 8.7.3, rechazando
    prerelease/sufijos; NDK API 28 con selección portable de versión/SDK exacto
    `platforms/android-35/android.jar` + `build-tools/35.0.0/aapt2`; JDK vía `JAVA_HOME`
    canonicalizado, `/usr/libexec/java_home -v 17+` en macOS o fallback `javac` con marcadores
    `release`/`bin/java`/`bin/javac` y `/usr` rechazado; Gradle probado con el JDK seleccionado en
    `JAVA_HOME`/`PATH`; herramientas del `PATH` canonicalizadas absolutas; default/`--build`
    `dust_cabi` arm64 cdylib + `dust_jni.c` NDK clang con
    `-Wl,--no-undefined -Wl,-z,max-page-size=16384` —alineación 16 KB del `.so` core depende del
    linker de Blood— + Gradle `:app:assembleDebug`, `--out-dir`; build puede necesitar red para
    deps de Gradle; `MISSING_PREREQUISITES` limpio, fixtures sintéticos `READY`/negativos y
    `--build --out-dir` falsos verificados, `tools/verify_android.sh` PASS; `.gitignore` cubre
    `app/build/`, `app/src/main/jniLibs/`, `.gradle/` y `local.properties`; APK real no construido
    aquí por faltar NDK/JDK/SDK/Gradle); empaquetado Linux
    `platform/linux` + `tools/package_desktop_ui.sh` (build completo
    final validado: tarball ~1.6 MB con `bin/dust-desktop-ui`, `.desktop`, icono SVG, README, LICENSE,
    THIRD-PARTY-NOTICES e `install.sh`; smokes del binario extraído 7/7 DS/3DS/Switch, `--diagnostics`,
    `desktop-file-validate`, `install.sh --prefix ... --destdir`, `ldd` sin `not found`;
    `libwgpu_native.so` externo no bundleado y riesgo de `RUNPATH` de build documentado;
    `tools/verify_packaging_repro.sh` PASS local con umask 002/022, dos builds con SHA-256 y bytes idénticos (el hash
    varía con el binario/epoch y es una instantánea de validación, no contrato fijo) y permisos normalizados; smoke de tarball+binario en `ci_checks.sh`); `platform/macos/package.sh`/`Info.plist`/`PACKAGE-README.md`/
    `THIRD-PARTY-NOTICES.md` y `platform/windows/package.ps1`/`installer.nsi`/`PACKAGE-README.md`/
    `THIRD-PARTY-NOTICES.md` son scripts/templates con CLI multi-consola documentada (smokes
    3DS/Switch; hashes headless 5f en CI `0x119d609d8730178c`/`0x52bda05e66a4a325`) no ejecutados
    fuera de Linux; hosts oficiales Metal/D3D12 sin wgpu-native, con requisitos documentados.
    `desktop_audio`/`desktop_gamepad` ya enlazan stubs null portables en macOS/Windows (Linux sigue
    con ALSA/evdev) y `desktop_presence_ipc` usa null en Windows: permiten compilar/chequear, pero
    no hay sonido/gamepad (ni presencia Discord en Windows) hasta backends nativos; compilación y
    runtime reales en macOS/Windows sin verificar.
  - C ABI: batería DS y helpers de audio por core (`test_cabi` DS/3DS/Switch OK).
- **Verificación:** con Blood **0.0.26**, `blood test` completo verificado: **938/938 passed**
  (listed/picked=938, executed=610, cached=328, failed=0, skipped=0, refused=0). Las fuentes
  contienen **938 bloques `test`** (conteos por paquete salen de `src/*.blood`, incluidos `ds` 176,
  `desktop_ui` 123, `desktop_hub` 105, `desktop_saves` 37, `desktop_console` 13, `desktop_gpu` 1,
  `desktop_control` 51 y `desktop_dialogs` 24). `blood check --all-errors` OK y `blood lint` con 0
  hallazgos en paquetes tocados/nuevos de la migración y 232 preexistentes en el resto del
  workspace. `tools/verify_desktop_ui.sh`
  **PASS 7/7** por defecto (5 ROMs homebrew DS 30f + 3DS/Switch 5f con `backend=blood_ui_headless`,
  hashes `0x119d609d8730178c`/`0x52bda05e66a4a325` y 3D `0xbc52c854787b4034`);
  `--skip-consoles` deja 5/5 DS y `--rom` sigue comparando un único ROM contra `dust-blood-bench`;
  `tools/verify_all.sh --frames 30` **RESULT OK** (Blood-only por defecto, 11 filas: oráculo
  congelado + `desktop_gpu C test` (310 checks) + `desktop_gpu_integration C ABI + host shim`
  (5/5 ROMs, 160 casos, 49 checks host shim) + WASM E2E/savestate + shell; la paridad legacy 5
  ROMs vs Rust requiere `--rust-parity`);
  `tools/verify_oracle.sh` 5/5 homebrew contra `tools/golden_oracle.json` sin invocar Rust;
  `tools/verify_web.sh --skip-build` PASS (WASM 974632 bytes, 11 grupos estáticos, 51 checks del
  servidor y E2E navegador real CDP con Brave: service worker/caché/precache, manifest e
  installability, reload offline, ROM por DataTransfer, frames, save/load y PNG screenshot;
  etapa de navegador `SKIP` distinto de `OK`, `--skip-build` respeta `DUST_WASM`/`DUST_ROMS_DIR`,
  fallo de ROMs `RESULT: FAIL`; verificado además Brave directo PASS, PATH sin navegador `SKIP`
  PASS, `DUST_REQUIRE_BROWSER=1` FAIL, rutas personalizadas PASS, fallo de ROM forzado
  `RESULT: FAIL` y limpieza SIGTERM exit 143 sin restos) y
  `tools/verify_android.sh` PASS (stub JNI + artefactos C ABI + Android static checks +
  sintaxis/`--help`/`--check` de `build_apk.sh` offline, `--check` `SKIP` si faltan
  SDK/NDK/JDK/Gradle); `platform/android/build_apk.sh --check` valida prerequisitos
  offline (hosts Linux x86_64/macOS, Windows rechazado; versiones release exactas Blood/JDK/Gradle
  y fallback JDK macOS; fixtures sintéticos `READY`/negativos), sin construir APK real aquí;
  `tools/ci_checks.sh` cubre
  C ABI, oráculo congelado (con binario Rust inexistente),
  C smokes/self-test de audio/gamepad (`packages/desktop_gamepad/build.sh`)/gpu/presence,
  `desktop_gpu_integration` (5/5, 160 casos, 5 hashes 1x, 49 checks host shim: 30 positivos + 19 rechazos), stub JNI,
  `platform/android/check_static.py` (12 grupos, incluidos recursos/iconos, persistencia y capturas),
  `packages/wasm/web/check_static.py` (11 grupos, caché v6 e install/update), test runtime del
  servidor web (`test_server.py`), smokes GDB/control y E2E daemon de `desktop_control_cli`
  (`packages/desktop_control_cli/tests/smoke.py`), validación estática de empaquetado (9 grupos),
  `desktop_ui` y smoke de empaquetado Linux (tarball + binario extraído).
  Empaquetado Linux: build completo final validado con tarball ~1.6 MB, contenido completo, smokes
  extraídos 7/7 DS/3DS/Switch, `--diagnostics`, `desktop-file-validate`, `install.sh --destdir` y
  `ldd` limpio; `tools/verify_packaging_repro.sh` PASS local (umask 002/022, dos builds con SHA-256 y bytes
  idénticos; el hash varía con el binario/epoch y es una instantánea de validación, no contrato fijo; permisos
  normalizados: dirs `755`, bin/install `755`, docs/`.desktop`/SVG `644`);
  `libwgpu_native.so` externo no bundleado y riesgo de `RUNPATH` documentado en
  `platform/linux/README.md`.
  `tools/smoke_desktop_ui_interactive.sh` **PASS** con el binario release actual en local con
  Xvfb+xdotool para DS/3DS/Switch (selector `--console ds|3ds|switch` o
  `SMOKE_DESKTOP_UI_CONSOLE`, por defecto `ds`; título/ROM/diagnostics por consola; en no-DS las
  aserciones de log se limitan a eventos comunes; ventana mapeada, F5 quicksave, F9 quickload,
  F12 PNG 256x384 393698 bytes en DS, F2 hub abrir/cerrar, Escape, salida limpia, log y
  diagnostics JSON); con presencia desactivada `strace` confirma que no hay llamadas
  `socket`/`connect` a Discord; CI lo ejecuta con `--skip-build --strict` (DS por defecto).
  `tools/bench_desktop_ui.sh --headless` valida hashes; `tools/soak_desktop_ui.sh` reporta RSS/p50/p99
  en modo bench sin pacing, y `--soak-seconds S` (entero positivo <=86400; rechaza >máx y combinación
  con `--headless`/`--headless-frames`/`--bench-frames`) ejecuta el soak interactivo real con auto-exit,
  `unset DUST_DISCORD_CLIENT_ID` y `--no-presence`; el arnés aísla `HOME`/`XDG_CONFIG_HOME`/cwd por
  corrida (no limpia `XDG_DATA_HOME`/`XDG_STATE_HOME`), valida `SOAK_DESKTOP_UI_TIMEOUT` como entero
  positivo (timeout por defecto S+60 s, 300 s en bench), parsea `DESKTOP_UI_SOAK` exigiendo frames>0,
  duración razonable (>=95 % o S−1 s, el mayor, y <=min(S+5 s, timeout)), `target_interval_ns`>0 e
  `input_to_present_samples/p50_ns/p99_ns` antes de `audio_stats` (todos o ninguno numéricos) y
  `audio_stats` campo a campo (`frames=N/M`, enteros no negativos para `underruns`/`overflows`/`dropped`/`latency_ms`/`rate`,
  enteros con signo para `volume_milli`/`drift_ppm`, flags 0/1; desconocidos o
  malformados fallan con detalle; vacío solo válido sin gates de audio), gates de audio
  `--require-audio`/`--max-audio-underruns N`/`--max-audio-latency-ms MS` (entero, usa
  `latency_ms`; exigen `--soak-seconds`, rechazan `--no-audio` y fallan si `audio_stats` está
  vacío —audio no habilitado/abierto—; `--require-audio` no exige `frames>0` porque `frames=N/M`
  es profundidad de cola instantánea, no acumulada; bench/headless rechaza gates de audio; no hay
  `--min-audio-frames`), valida
  `--max-p99-ms`/`--max-input-p99-ms` (`--max-p99-ms` se aplica a wall p99 en bench y soak;
  `--max-input-p99-ms` exige `--soak-seconds`, se rechaza en bench/headless y falla si falta el p99
  de input o lo excede; ayuda del arnés actualizada)/`--min-cadence-pct`
  como números no negativos no vacíos y los aplica (tabla con `input->present n` y `p50/p99 ms`; el tope
  `SOAK_SAMPLE_CAP` trunca los percentiles wall/present/input-to-present y el vector/contador
  `input_to_present_samples`, sin afectar `frames`/totales wall/`fps_mean`/`cadence_pct` de la
  corrida completa); verificación corta directa de 5 s bajo Xvfb **PASS** ~5001 ms y cadencia ~86 % en Xvfb;
  soak real de 60 s con PCM nulo (`DESKTOP_AUDIO_PCM=null`) **PASS** en DS/3DS/Switch con
  `--require-audio --max-audio-underruns 0 --max-audio-latency-ms 50` (`audio_stats`: rates/rings
  DS 32768/4096, 3DS 32728/4091, Switch 48000/6000; 0 underruns, latencia 0 ms, wall p99
  ~19–20 ms, `input->present n`=0 sin input; antes 1 s PASS con `frames=0/4096`, 0 underruns,
  latencia <=50 ms; consolas con `audio.enabled=true`); hashes release 7/7 sin cambios, 3D
  `bc52c854...`; sostenido 15–30 min/hardware p99 a 59.8261 Hz pendiente, sin resultado
  long-run). Bench con ventana en `homebrew_ds_3d.nds` 30f: `backend=blood_ui ...
  wall_ms_per_frame=5.027 fb_hash=0xbc52c854787b4034 on_target_frames=29 target_cadence_pct=96.67`.
  Host `ui` Linux: Clang 19+, `wgpu-native` v29, dev packages Wayland/XCB/xkbcommon/FreeType/
  HarfBuzz/Fontconfig/dbus/vulkan; wrapper/sysroot local `/tmp/opencode/llvm/bin/wgpu-clang` +
  `/tmp/opencode/sysroot` autodetectado si existe (setup del entorno, no repo). CI:
  `.github/workflows/blood-bench.yml` define `BLOOD_TOOLCHAIN: local` en job env y
  `BLOOD_CC: clang-19` por paso solo en `Blood typecheck and unit tests`,
  `Build Blood desktop_ui frontend and headless smoke` y
  `Run supplementary desktop package and C checks`; cachea `~/.blood` con clave
  `blood-toolchain-0.0.26-...` y falla en `Verify Blood toolchain version` si
  `blood --version` no es `0.0.26`; valida en fail-fast con `bash -n` los 24 scripts shell del experimento
  (incluidos 7 build scripts de paquetes y `platform/android/build_apk.sh`) y con `ast.parse` los 11 ficheros Python listados, fallando si
  falta o es inválido alguno; instala dependencias
  (incluido `xdotool`) y `wgpu-native` v29.0.1.1, compila `dust_desktop_ui.main`, corre smokes
  headless DS (`fb_hash` `0xbc52c854787b4034`), 3DS (`0x119d609d8730178c`) y Switch
  (`0x52bda05e66a4a325`), ejecuta `timeout 120 bash
  tools/smoke_desktop_ui_interactive.sh --skip-build --strict` bajo Xvfb tras el smoke headless (DS
  por defecto; DS/3DS/Switch verificados con `--console`/`SMOKE_DESKTOP_UI_CONSOLE`),
  `tools/ci_checks.sh` (incluye `check_static` Android 12 grupos, web 11 grupos, test runtime del
  servidor web, validación estática de empaquetado 9 grupos y smoke de empaquetado Linux), luego el
  paso `Audit Rust migration (F5 burn-down)` se ejecuta siempre (no depende de Blood) y falla si
  falta `tools/audit_rust_migration.sh`, ejecuta
  `bash tools/audit_rust_migration.sh --json > target/rust-migration-audit.json` y valida el schema
  `dust-rust-migration-audit` imprimiendo los totales del resumen (falla si la salida es inválida);
  el artefacto `blood-bench-reports` sube ese JSON y los informes de bench (`if-no-files-found: warn`),
  bench
  headless + smoke con ventana bajo `xvfb-run -a` envuelto en `timeout 60`, y compila `dust_wasm` con
  `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full` + E2E WASM, y
  después (condicional a Blood disponible) `Setup Chrome for WASM browser CDP E2E`
  (`browser-actions/setup-chrome@v1`, `install-dependencies: true`) +
  `Run Blood WASM browser CDP E2E` (`DUST_REQUIRE_BROWSER=1 node
  packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
  target/roms/homebrew_ds.nds` desde `experiments/blood-dust`, `DUST_BROWSER_BIN`
  del output `chrome-path`; YAML/run blocks validados localmente, Actions no
  ejecutadas localmente)
  (por defecto Blood-only con oráculo congelado en `ci_checks` + `bench_desktop_ui`; los pasos Rust de toolchain/bench/paridad son opt-in vía `workflow_dispatch` con `rust_parity=true`). `verify_desktop_ui.sh --skip-build` PASS 7/7.
- **Pendiente F0a/F0b/F1–F5:** p99 sostenido a **59.8261 Hz** (soak interactivo `--soak-seconds` ya
  implementado con verificación corta de 5 s en Xvfb; faltan ejecución sostenida 15–30 min y
  hardware real, sin resultado long-run aún) y
  **0 asignaciones/recreaciones por frame** (bloqueado por texturas externas Linux upstream); soak de
  audio <30 ms/0 underruns 15–30 min y hardware real; input-to-photon vs SDL2 (gate real bloqueado
  por el host `ui` oficial fijado 0.0.26: timestamps en dispatch/poll y no en llegada OS, sin
  present fence Linux —`blood_ui_gpu_fence` stub, `wgpuDevicePoll` mide encolado, no fotón— y sin
  `EV_KEY_UP` en X11/Wayland; el fallback SDL2 tampoco aporta timestamps/soak. Ya hay proxy
  poll→present-return implementado (`input_to_present_*`, tests y soak corto verificados), distinto
  del gate real; el gate real exige timestamps/fence upstream o fotodiodo de hardware); runtime real macOS/Windows sin verificar (stubs null portables
  añadidos para audio/gamepad/presence; faltan backends nativos CoreAudio/WASAPI/gamepad y
  compilación/runtime reales verificados); cablear CLI/control en `desktop_ui` (dialogs y presencia
  opcional ya cableados); completar 3DS/Switch (Hub/recents/Settings/Saves gestionados/Log/Firmware,
  quick save/load F5/F9, logging y audio de consola ya cableados, bindings de teclado desde config
  cargada; Debug sigue solo DS y Launch gated con `launch_supported=false`/no-op en consolas; audio
  pausado con Hub abierto y texto del Log sin colisión con hotkeys) y paridad de vistas debug/hotkeys; F3
  integrar `desktop_gpu` en runtime `ui` oficial con render-to-texture/SSIM/≥90% FPS (bloqueado
  upstream: `ui` Linux sin `CAP_EXTERNAL_TEX`/texturas externas y `desktop_gpu` sin API
  same-device; sin cableado GPU runtime ni opt-in interino de roundtrip CPU); F4 APK
  Android real/on-device (driver `platform/android/build_apk.sh` y `--check` con fixtures
  sintéticos `READY`/negativos y `tools/verify_android.sh` PASS existen; faltan NDK/JDK/SDK/Gradle)
  y driver standalone `desktop_web/check.mjs`; `verify_web.sh` cubre navegador real Chromium vía
  CDP (`test_browser.mjs`), y CI ejecuta esa etapa tras los E2E Node WASM con
  `browser-actions/setup-chrome@v1` y `DUST_REQUIRE_BROWSER=1` cuando Blood está disponible
  (YAML/run blocks validados localmente, Actions no ejecutadas localmente); quedan pendientes
  la instalación PWA real del SO y Firefox/Safari manuales/sin verificar, y `verify_android.sh`
  no sustituye un build Android real;
  F5 retirada de Rust en progreso: default Blood-only + Rust opt-in (oráculo congelado en
  `tools/golden_oracle.json` + `verify_oracle.sh`; SDL2 `packages/desktop` fallback hasta F5).
  Auditoría F5: 144 referencias Rust/oráculo en 8 ficheros = 119 paridad legacy opt-in (tras
  `--rust-parity`/`--with-rust`/`BENCH_WITH_RUST`), 21 oráculo golden congelado, 3 guards de
  migración/test y 1 aviso CI opcional (los 2 comentarios doc-only ya fueron reescritos,
  146→144 refs/10→8 ficheros, sin cambio de comportamiento). El warning del audit es esperado
  mientras queden paridad Rust opt-in y oráculo congelado, por decisión; no implica retirada
  total de Rust.
