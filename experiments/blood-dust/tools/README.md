# tools

Índice de paquetes y comandos por paquete: `packages/README.md`.

## `verify_all.sh`

Verificación integral del laboratorio `blood-dust`: typecheck, tests, oráculo
congelado, checks C GPU (`desktop_gpu`/`desktop_gpu_integration`) y E2E WASM en Node. **Por defecto es Blood-only**: no compila ni invoca
Rust ni ejecuta `compare_roms.py`; la paridad legacy de los 5 ROMs contra Rust es
opt-in con `--rust-parity` o `DUST_VERIFY_RUST=1`. No arranca servidores en
segundo plano y termina con un resumen `OK`/`FAIL`/`SKIP` por etapa (exit code 1
si alguna falla).

```bash
tools/verify_all.sh                # Blood-only: 30 frames, oráculo congelado + GPU C/integration + WASM (11 filas)
tools/verify_all.sh --skip-wasm    # sin compilación/E2E WASM
tools/verify_all.sh --skip-oracle  # sin oráculo congelado
tools/verify_all.sh --frames 60    # otro número de frames (omite el oráculo: golden de 30)
tools/verify_all.sh --quick        # SKIP_WASM=1/SKIP_ORACLE=1 + 5 frames por defecto (--frames explícito manda; --skip-* redundantes)
tools/verify_all.sh --rust-parity  # legacy: añade build Rust + paridad 5 ROMs vs Rust
DUST_VERIFY_RUST=1 tools/verify_all.sh  # equivalente a --rust-parity
```

Etapas que ejecuta (desde `experiments/blood-dust/`):

1. `blood check --all-errors`
2. `blood test` (incluye `desktop_core`: 11 tests de worker/triple buffer y estrés/concurrencia con hilo real, con guard de deadline de 10 s)
3. `python3 tools/gen_homebrew_roms.py target/roms` (solo si faltan ROMs)
4. `blood build dust_bench_cli.main --release -o target/dust-blood-bench`
5. (solo con `--rust-parity`/`DUST_VERIFY_RUST=1`) `cargo build --release --manifest-path rust-bench/Cargo.toml`
   si falta el binario; sin opt-in esta etapa no existe y se registra `Rust parity SKIP`
6. (solo con opt-in Rust) `python3 tools/compare_roms.py --require-all --frames $FRAMES target/roms/<rom>`
   para los 5 ROMs `homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`,
   `homebrew_ds_affine.nds` y `homebrew_ds_3d.nds` (imprime `MATCH`/`DIFF` por ROM)
7. `oracle golden`: si existen `tools/verify_oracle.sh` y `tools/golden_oracle.json`
   y `--frames` es 30 (baseline congelado), ejecuta `tools/verify_oracle.sh --skip-build`
   reutilizando `target/dust-blood-bench` con `DUST_RUST_BENCH_BIN=/nonexistent/dust-rust-bench`;
   con `--skip-oracle`, `--frames != 30` o golden ausente registra `SKIP`, y si falta
   el binario Blood registra `FAIL`
8. `desktop_gpu`: `bash packages/desktop_gpu/build.sh` (C11 standalone sobre
   `wgpu-native` v29; autodetecta `WGPU_NATIVE_PREFIX` en `/tmp/opencode/wgpu-native`,
   `/usr/local` o `/usr`; espera 310 checks `PASS` de núcleo GPU; `build/` está en
   `.gitignore`)
9. `desktop_gpu_integration`: `bash packages/desktop_gpu_integration/build.sh` con
   `BLOOD_BIN=<Blood 0.0.26>`, `BLOOD_TOOLCHAIN` (`local` por defecto),
   `DUST_BLOOD_CORE_LIB=target/libdust_blood_core.so` y `DUST_ROMS_DIR=target/roms`
   (compila el C ABI si faltan lib/header y genera ROMs si faltan); ejecuta 5/5 ROMs
   homebrew con 160 casos present pixel-exactos, 5 checks de hash 1x y 49 checks del host
   shim (30 positivos + 19 rechazos)
10. (sin `--skip-wasm` ni `--quick`) compila `dust_wasm` con
   `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`, copia el `.wasm` a
   `packages/wasm/web/dust_blood.wasm` y ejecuta:
   - `node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm`
   - `node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm`

El resumen final imprime una fila por etapa registrada: por defecto Blood-only (30 frames,
sin `--skip-*`) son 11 filas (typecheck, tests, ROMs, build bench Blood, `Rust parity SKIP`,
oráculo, `desktop_gpu C test`, `desktop_gpu_integration C ABI + host shim`, build WASM y
los dos E2E WASM). Con `--rust-parity` añade build Rust + 5 paridades; sin opt-in registra
`Rust parity SKIP`. Con `--skip-oracle` el oráculo registra `SKIP`; con `--quick` se fijan
`SKIP_WASM=1`, `SKIP_ORACLE=1` y 5 frames (salvo `--frames`): no se compila/ejecuta el bloque
WASM ni el oráculo, pero el resumen registra `WASM build + E2E SKIP` y `oracle golden SKIP`
(y sigue ejecutando las dos etapas GPU).

Exige Blood `0.0.26` exacta (el workspace lo fija) y la resuelve entre
`BLOOD_026_BIN`, `blood` del `PATH`, `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood`
y `~/.blood/bin/blood`; si solo encuentra otra versión falla con error claro
(exit 1). Un `BLOOD_026_BIN` relativo se ancla al cwd del llamador antes de
entrar al directorio del experimento. Canonicaliza las rutas con fallback portable (`readlink -f`, `realpath`,
`python3` o `pwd -P` + resolución de symlinks) y, al resolver la toolchain local
`0.0.26` (aunque `/tmp` sea symlink, p.ej. `/private/tmp` en macOS), exporta
`BLOOD_STD_STORE` al `std-store` canónico salvo override del llamador. Este
enforcement exacto también está en `bench.sh`, `bench_desktop.sh` y CI; en cambio
`verify_desktop_ui.sh`, `bench_desktop_ui.sh`, `verify_oracle.sh`,
`soak_desktop_ui.sh` y `package_desktop_ui.sh` usan el patrón preferir/fallback
(`BLOOD_026_BIN` si está definido →
`/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` si es ejecutable → `blood` del
`PATH`, sin validar versión ni caer a `~/.blood/bin/blood`; un
`BLOOD_026_BIN` definido no ejecutable falla), y `verify_web.sh` y
`verify_android.sh` también prefieren `0.0.26` y caen a cualquier `blood` del
`PATH` sin comprobar la versión. Autodetecta el wrapper/sysroot local
(`/tmp/opencode/llvm/bin/wgpu-clang`, `/tmp/opencode/sysroot`). `--help` lista
todas las opciones.

## `verify_web.sh`

Verificación F4 del shell web/PWA: compila `dust_wasm` con Blood (prefiere
0.0.26; `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full` a
`target/dust_blood.wasm`), valida la cabecera WASM, genera los 5 ROMs homebrew
si faltan y ejecuta los E2E Node `run_e2e_wasm.mjs` (core) y
`run_e2e_wasm_rom.mjs` (ROMs + shell), `packages/wasm/web/check_static.py`,
`packages/wasm/web/tests/test_server.py` y el E2E navegador real raw-CDP
`packages/wasm/web/tests/test_browser.mjs` (con `DUST_WASM` y `DUST_ROM`;
`test_browser.mjs` acepta también `[wasm] [rom]` posicionales, que tienen
precedencia sobre esas variables; CI usa posicionales). La
etapa de navegador usa `DUST_BROWSER_BIN` o busca Brave/Chrome/Chromium en el
`PATH`; un `DUST_BROWSER_BIN` definido pero inválido/no ejecutable falla con
exit 1 aunque `DUST_REQUIRE_BROWSER` no sea 1; sin navegador imprime `SKIP` y sale 0,
salvo `DUST_REQUIRE_BROWSER=1` que falla; `verify_web.sh` registra `SKIP` (no `OK`) si
`test_browser.mjs` imprime `SKIP:`. Imprime `OK`/`FAIL`/`SKIP` por etapa y
`RESULT: PASS|FAIL` (exit 1 si alguna falla). La generación de ROMs va por
`run_stage`, así que si falla imprime `RESULT: FAIL` normal. Prefiere/autodetecta
Blood 0.0.26 en orden `BLOOD_026_BIN`, `/tmp/opencode/bloodtc/.../0.0.26/blood`,
`blood` del `PATH` y `~/.blood/bin/blood`; si no hay 0.0.26 cae a cualquier `blood`
del `PATH` sin exigir versión exacta (falla solo si no encuentra compilador), y
autodetecta el wrapper/sysroot local. Opciones: `--skip-build` (reutiliza
`target/dust_blood.wasm` y respeta `DUST_WASM`/`DUST_ROMS_DIR` del llamador; el
modo build usa las rutas `target/dust_blood.wasm`/`target/roms` y genera los
ROMs solo si falta alguno de los cinco, reutilizando los existentes), `--help`. Verificado: Brave directo PASS, `verify_web.sh --skip-build` PASS, PATH
sin navegador `SKIP` PASS, `DUST_REQUIRE_BROWSER=1` FAIL, rutas `DUST_WASM`/ROM
personalizadas PASS, fallo de ROM forzado `RESULT: FAIL` y limpieza SIGTERM exit
143 sin restos.

```bash
tools/verify_web.sh
tools/verify_web.sh --skip-build
```

`test_browser.mjs` (Node 22 sin dependencias) usa shell, servidor y perfil del
navegador temporales y verifica service worker, caché y todos los assets
precacheados, manifest/installability, reload offline, carga de ROM vía
`DataTransfer`, frames, save/load, descarga PNG y cero excepciones no capturadas.
También stubea un `AudioContext`/`AudioWorkletNode` suspendido y comprueba el
resume inicial acotado a 250 ms, que no se rearme en cargas repetidas de ROM, el
alta/baja real de listeners de gesto persistentes, el reintento tras timeout
pendiente de 500 ms, el fallback tras rechazo y el cierre/reset/reintento del
contexto si falla `addModule`. Dos cargas de ROM solapadas mientras el resume
inicial sigue pendiente comparten una única entrada/timer de resume y una sola
llamada `ctx.resume()`, con un único fallback a listeners de gesto y limpieza
posterior.
Cubre Chromium/Brave/Chrome; instalación PWA real del SO, Firefox y Safari
siguen manuales/sin verificar. En CI, el workflow ejecuta esta etapa tras los
E2E Node WASM cuando Blood está disponible (`Setup Chrome for WASM browser CDP
E2E` con `browser-actions/setup-chrome@v1` `install-dependencies: true`, luego
`Run Blood WASM browser CDP E2E` con `DUST_REQUIRE_BROWSER=1 node
packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
target/roms/homebrew_ds.nds` desde `experiments/blood-dust` y `DUST_BROWSER_BIN`
del output `chrome-path`); YAML/run blocks validados localmente, Actions no
ejecutadas localmente. En local, `verify_web.sh`/`test_browser.mjs` siguen
haciendo `SKIP` si no hay navegador salvo `DUST_REQUIRE_BROWSER=1` (un
`DUST_BROWSER_BIN` inválido/no ejecutable sale 1 siempre).

## `verify_android.sh`

Verificación F4 offline de Android: ejecuta el stub JNI de host
(`packages/android_jni/build_test.sh`), comprueba los artefactos C ABI
(`target/libdust_blood_core.so` y `target/dust_core.h`) y ejecuta
`platform/android/check_static.py` (12 grupos estáticos). Si existe
`platform/android/build_apk.sh`, valida su sintaxis (`bash -n`), `--help` y
`--check` (preflight offline sin crear artefactos: Blood 0.0.26, JDK 17+,
Gradle 8.9+, SDK 35/build-tools 35.0.0 y NDK API 28; si falta algo lo reporta
como `SKIP` y no falla la verificación). No usa SDK/NDK/Gradle/Kotlin, no
compila APK ni valida arm64/on-device. Prefiere/autodetecta Blood 0.0.26 en orden
`BLOOD_BIN`/`BLOOD_026_BIN`, `/tmp/opencode/bloodtc/.../0.0.26/blood`, `blood` del
`PATH` y `~/.blood/bin/blood`; si no hay 0.0.26 cae a cualquier `blood` del `PATH`
sin exigir versión exacta (el `--check` de `build_apk.sh` sí valida 0.0.26 exacta,
pero solo como preflight `SKIP`). Exporta `BLOOD_TOOLCHAIN=local`; usa `CC` (por defecto `cc`), sin wrapper/sysroot de `ui`. Imprime `OK`/`FAIL` por etapa y
`RESULT: PASS|FAIL` (exit 1 si algo falla). Opciones: `--skip-build` (exige
reutilizar `target/libdust_blood_core.so`/`target/dust_core.h` existentes; aún
compila y ejecuta el stub JNI), `-h`/`--help`.

```bash
tools/verify_android.sh
tools/verify_android.sh --skip-build
```

## Otros scripts y benchmarks

- `gen_homebrew_roms.py`: genera los ROMs homebrew deterministas en `target/roms/`.
- `compare_roms.py`: compara hashes `ROM_RESULT` entre los harness Blood y Rust (5 ROMs homebrew DS, 2D + 3D, y ROMs reales como `ref660.nds`).
- `../bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 3`: benchmark legacy intercalado Blood vs Rust de los 5 ROMs DS homebrew con tabla combinada y puerta de paridad. Requiere `--with-rust` o `BENCH_WITH_RUST=1`; sin opt-in sale con error y remite a `tools/verify_oracle.sh` / `tools/bench_desktop_ui.sh`. Compila/usa el binario nativo `dust_bench_cli.main` (`BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full`); `--rom-homebrew` (y `--rom-only`) sale tras la comparativa nativa sin compilar WASM, mientras que en los modos que llegan a la suite completa se compilan además, salvo `--skip-wasm`, los WASM `dust_wasm_bench` y `dust_wasm` (`--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`).
- `../bench.sh --with-rust --rom-only --rom /ruta/rom.nds --rom-frames 30 --runs 3`: benchmark legacy intercalado con verificación de paridad sobre un ROM real (p.ej. `ref660.nds` a 30/120 frames).
- `../bench_desktop.sh --rom-homebrew --frames 30 --runs 3`: comparativa de frontends desktop con `emu`/`present`/`wall` ms/frame y `fb_hash`; por defecto Blood-only (`blood_desktop` + `blood_headless`), `--with-rust`/`BENCH_WITH_RUST=1` añade Rust desktop/headless/C ABI con binarios Rust precompilados (no los compila; falla si faltan) y `--skip-rust-desktop` es alias del default Blood-only. Exige Blood `0.0.26` exacta con el mismo resolver que `verify_all.sh`/`bench.sh` (`BLOOD_026_BIN` → `blood` del `PATH` → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` → `~/.blood/bin/blood`, canonicalización portable y `BLOOD_STD_STORE` local canónico; un `BLOOD_026_BIN` relativo se ancla al cwd del llamador antes de entrar al directorio del experimento) y rechaza otra versión con error claro. En ROMs cifrados usar `--rom <rom.nds>`.

## `verify_desktop_ui.sh`

Verifica el frontend desktop Blood `packages/desktop_ui` (`dust_desktop_ui.main`,
binario `target/dust-desktop-ui`) en modo headless usando el paquete oficial de
primera parte Blood `ui`/`ui.tokens` (fijado en `experiments/blood-dust/package.lock`
a `refs/tags/v0.0.26` commit `5e39bf1d...`; caché `~/.cache/blood/v1/pkgs/...`, sin
UI vendorizada). Requiere Blood **0.0.26** (workspace fijado), el host Linux oficial
de `ui` con **Clang 19+** (C23 `#embed` en `pkg/ui/linux/shaders_wgsl.h`; Clang 18
falla), **wgpu-native v29** y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/
HarfBuzz/Fontconfig (y dbus/vulkan). Resuelve el compilador Blood en orden
`BLOOD_026_BIN` (si está definido) → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood`
(si es ejecutable) → `blood` del `PATH`; no valida la versión ni tiene fallback a
`~/.blood/bin/blood`, y un `BLOOD_026_BIN` definido no ejecutable falla con error.
Si existe el wrapper/sysroot local `/tmp/opencode/llvm/bin/wgpu-clang`
(Clang 19) y `/tmp/opencode/sysroot/...`, `verify_desktop_ui.sh` y `verify_all.sh`
lo autodetectan exportando `BLOOD_CC`, `PKG_CONFIG_PATH`, `LIBRARY_PATH` y
`LD_LIBRARY_PATH` (setup del entorno local, no código del repo). Compila el paquete y
genera los ROMs homebrew si faltan; por defecto ejecuta los 5 ROMs homebrew DS (30
frames, hashes `fb_hash` conocidos —3D `homebrew_ds_3d.nds`=`0xbc52c854787b4034`—,
o contra `target/dust-blood-bench` si se usan
otros frames) y además comprueba 3DS (`homebrew_3ds.3dsx`, 5 frames,
`0x119d609d8730178c`) y Switch (`homebrew_nx.nro`, 5 frames,
`0x52bda05e66a4a325`), exigiendo `backend=blood_ui_headless` en consolas. Resultado
por defecto `RESULT: PASS (7/7)`; `--skip-consoles` omite 3DS/Switch y conserva
`PASS (5/5)` solo DS. `--rom` verifica un único ROM contra `dust-blood-bench`
(sin consolas). Imprime `PASS`/`FAIL` por ROM y `RESULT: PASS|FAIL`, con exit code
1 si hay discrepancia o falta el binario. Acepta `DUST_DESKTOP_UI_BIN` (binario
UI, por defecto `target/dust-desktop-ui`) y `DUST_BLOOD_BENCH_BIN` (binario
bench, por defecto `target/dust-blood-bench`).

```bash
tools/verify_desktop_ui.sh                    # 5 ROMs DS + 3DS/Switch (7/7)
tools/verify_desktop_ui.sh --skip-consoles    # solo 5 ROMs homebrew DS (5/5)
tools/verify_desktop_ui.sh --frames 60        # paridad DS contra dust-blood-bench
tools/verify_desktop_ui.sh --rom /ruta/rom.nds --frames 30  # un ROM vs oráculo
tools/verify_desktop_ui.sh --skip-build       # reutiliza target/dust-desktop-ui
```

## `bench_desktop_ui.sh`

Benchmark del frontend desktop Blood `packages/desktop_ui` (`dust_desktop_ui.main`,
binario `target/dust-desktop-ui`) con el paquete oficial Blood `ui`. Ejecuta
`--headless --bench-frames N` (backend `blood_ui_headless`) o `--bench-frames N`
con ventana (backend `blood_ui`, requiere `DISPLAY` o `WAYLAND_DISPLAY`; en
entorno sin display usar `xvfb-run -a`), parsea la línea `DESKTOP_UI_BENCH`
(`rom`, `backend`, `frames`, `emu_ms_per_frame`, `present_ms_per_frame`,
`wall_ms_per_frame`, `emu_p50_ns`/`emu_p99_ns`, `present_p50_ns`/`present_p99_ns`,
`fb_hash`) y emite una tabla Markdown (o `--output json`). Por defecto recorre
los 5 ROMs homebrew DS, genera los ROMs si faltan y comprueba `fb_hash` contra
los hashes conocidos de 30 frames (`d441745aa1af2325`, `85b79a202ddf56aa`,
`9a024109e3df4494`, `4bb1203367c3b2b8`, `bc52c854787b4034`) para los ROMs
homebrew a 30 frames; con `--rom` o `--frames != 30` marca `skipped` salvo que
el ROM sea uno de esos homebrew a 30 frames. Autodetecta el compilador Blood
en orden `BLOOD_026_BIN` (si está definido) → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood`
(si es ejecutable) → `blood` del `PATH`; no valida la versión ni cae a
`~/.blood/bin/blood`, y un `BLOOD_026_BIN` definido no ejecutable falla con error.
También autodetecta el wrapper/sysroot local `/tmp/opencode/llvm/bin/wgpu-clang` +
`/tmp/opencode/sysroot` igual que `verify_desktop_ui.sh`; si no existen usa las
dependencias del sistema (Clang 19, `wgpu-native` v29, Wayland/XCB/FreeType/
HarfBuzz/Fontconfig). Compila `target/dust-desktop-ui` salvo `--skip-build`.
Opciones: `--headless`, `--rom <path>`, `--frames N` (30 por defecto),
`--runs R` (1 por defecto), `--skip-build`, `--no-audio`/`--no-gamepad`
(reenviados a `desktop_ui`), `--output markdown|json` y `-h`/`--help`.
Acepta `DUST_DESKTOP_UI_BIN` (binario UI, por defecto `target/dust-desktop-ui`)
y `BENCH_DESKTOP_UI_TIMEOUT` (timeout por corrida, 300 s por defecto).

```bash
tools/bench_desktop_ui.sh --headless --frames 30 --skip-build
tools/bench_desktop_ui.sh --frames 30 --runs 3 --skip-build
tools/bench_desktop_ui.sh --headless --rom target/roms/homebrew_ds_3d.nds --frames 30 --output json
tools/bench_desktop_ui.sh --headless --frames 30 --no-audio --no-gamepad --skip-build
xvfb-run -a tools/bench_desktop_ui.sh --frames 5 --rom target/roms/homebrew_ds_3d.nds --skip-build
```

En CI (`.github/workflows/blood-bench.yml`, Blood-only por defecto; toolchain/cache/build Rust
y bench/paridad Rust son opt-in solo con `workflow_dispatch` input `rust_parity=true`; job env
solo `BLOOD_TOOLCHAIN=local`; `BLOOD_CC: clang-19` por paso únicamente en typecheck/tests,
build `desktop_ui` y `ci_checks`; caché de `~/.blood` con clave `blood-toolchain-0.0.26-...` y
paso `Verify Blood toolchain version` que falla si `blood --version` no es `0.0.26`) el paso
headless ejecuta también
smokes multi-consola `--console 3ds --rom target/roms/homebrew_3ds.3dsx
--headless-frames 5` (`fb_hash=0x119d609d8730178c`) y `--console switch --rom
target/roms/homebrew_nx.nro --headless-frames 5`
(`fb_hash=0x52bda05e66a4a325`), además de
`tools/bench_desktop_ui.sh --headless --frames 30 --skip-build`, y guarda
`target/desktop-ui-bench-report.md` como artefacto (junto con
`target/rust-migration-audit.json` y los demás informes); el smoke con ventana bajo
`xvfb-run -a` envuelto en `timeout 60` (5 frames, `mesa-vulkan-drivers`/lavapipe) es informativo
(`continue-on-error`). Además, tras el smoke headless, CI ejecuta
`timeout 120 bash tools/smoke_desktop_ui_interactive.sh --skip-build --strict`
(`xdotool` instalado en dependencias; DS por defecto; 3DS/Switch se seleccionan con
`--console`/`SMOKE_DESKTOP_UI_CONSOLE` y están verificados en local). El paso temprano de validación comprueba en fail-fast con
`bash -n` los 24 scripts shell del experimento (incluidos 7 build scripts de paquetes y `platform/android/build_apk.sh`) y con
`ast.parse` los 11 ficheros Python listados, fallando si falta o es inválido alguno. El build WASM de CI usa `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`. Tras los E2E Node WASM, y condicional a Blood disponible, CI instala Chrome con `browser-actions/setup-chrome@v1` (`install-dependencies: true`) y ejecuta `DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm target/roms/homebrew_ds.nds` en `experiments/blood-dust` con `DUST_BROWSER_BIN` del output `chrome-path`; YAML/run blocks validados localmente, Actions no ejecutadas localmente.

## `soak_desktop_ui.sh`

Verificación F0a de pacing/soak de `target/dust-desktop-ui`, autodetectando
Blood 0.0.26 y el toolchain local igual que `bench_desktop_ui.sh`. Al arrancar
hace `unset DUST_DISCORD_CLIENT_ID` para que una presencia heredada no active
Discord IPC. Tiene dos modos:

- **Bench/headless** (por defecto): ejecuta un baseline headless con el mismo
  ROM/frames y luego `R` corridas (`--headless` o ventana, por defecto ventana)
  con `--bench-frames N`. Requiere que `fb_hash` coincida con el baseline
  headless; parsea `DESKTOP_UI_BENCH` (wall/emu/present p50/p99, FPS, cadencia,
  `on_target_frames`, `audio_samples`, `fb_hash`), mide RSS máximo con
  `/usr/bin/time -v` y avisa si crece >20 MB entre la primera y la última
  corrida (`RSS growth`). Por defecto solo reporta; `--max-p99-ms MS` y
  `--min-cadence-pct PCT` (números no negativos; valores vacíos/inválidos
  fallan) convierten el exceso en FAIL. `--bench-frames` en `desktop_ui` no
  duerme el pacing, así que wall/FPS miden throughput sin pacing y
  `target_cadence_pct` es sintética (contra 16.67 ms sin espera), no cadencia
  interactiva. Timeout por defecto 300 s (override con
  `SOAK_DESKTOP_UI_TIMEOUT`, entero positivo).
- **Soak interactivo** (`--soak-seconds S`): entero positivo `<=86400` (el
  arnés y `desktop_ui` rechazan `>86400` y valores vacíos/cero/no numéricos;
  implica ventana y el arnés rechaza combinarlo con `--headless`; `desktop_ui`
  también rechaza `--headless`/`--headless-frames`/`--bench-frames`), lanza
  `desktop_ui --soak-seconds S --no-presence` por corrida con un directorio
  aislado propio (`HOME`, `XDG_CONFIG_HOME`, cwd y log; no limpia
  `XDG_DATA_HOME`/`XDG_STATE_HOME` heredados; el sidecar de batería `<rom>.sav`
  junto al ROM no se aísla ni copia, así que un ROM con batería puede
  leer/escribirlo entre corridas), timeout por defecto `S+60` s
  (override con `SOAK_DESKTOP_UI_TIMEOUT`, entero positivo; valores vacíos/cero/
  no numéricos fallan) y parsea `DESKTOP_UI_SOAK` (frames, `duration_ms`,
  `target_interval_ns`, wall p50/p99, FPS p50/p99/media, cadencia, present
  p50/p99, `input_to_present_samples/p50_ns/p99_ns` antes de `audio_stats` y
  stats de audio). Requiere línea completa y verifica `frames>0`,
  `duration_ms` razonable (`>=` 95 % de S o S−1 s, el mayor, y `<=` min(S+5 s, timeout)) y
  `target_interval_ns>0`; los tres campos `input_to_present_*` se aceptan todos
  o ninguno y deben ser numéricos. `audio_stats` se parsea y valida campo a campo
  (`frames=N/M`, enteros no negativos para `underruns`/`overflows`/`dropped`/`latency_ms`/`rate`,
  enteros con signo para `volume_milli`/`drift_ppm`, `muted/paused/fast_forward` 0/1); campos
  desconocidos o malformados fallan con detalle, y vacío solo es válido sin gates
  de audio. Gates de audio (todos exigen `--soak-seconds`, rechazan `--no-audio`
  y fallan si `audio_stats` está vacío —audio no habilitado/abierto—):
  `--require-audio` (basta `audio_stats` no vacío y parseable; no exige
  `frames>0` porque la profundidad de cola `frames=N/M` es instantánea al salir,
  no acumulada), `--max-audio-underruns N` y `--max-audio-latency-ms MS`
  (entero; usa `latency_ms`). Bench/headless rechaza los gates de audio (no hay
  `audio_stats`); no existe gate de frames mínimos de audio. `--max-p99-ms`
  (wall p99, aplicable en bench y soak), `--max-input-p99-ms` (exige
  `--soak-seconds`, rechazado en bench/headless; falla si falta el p99 de input
  o lo excede) y `--min-cadence-pct` se aplican a wall p99, input-to-present p99
  y `cadence_pct` reales. `desktop_ui` mide periodos
  reales con pacing por deadline absoluto, auto-exit y muestras capadas a
  `SOAK_SAMPLE_CAP` (262144; ~72.8 min a 60 Hz, ~18.2 min a 240 Hz), e incluye
  el proxy input-to-present poll→present-return. La tabla Markdown incluye
  `input->present n` y `input->present p50/p99 ms`. El tope es un prefijo:
  aunque `--soak-seconds` admite hasta 86400 (24 h),
  pasadas las 262144 muestras `frames`, totales de wall, `wall_ms_per_frame`,
  `fps_mean`, `on_target_frames`, `dropped_frames` y `cadence_pct` siguen
  contando la corrida completa, mientras que percentiles (wall/present/
  input-to-present p50/p99 y `fps_p50`/`fps_p99` derivados) y el vector/contador
  `input_to_present_samples` (columna `input->present n`) solo reflejan el
  prefijo; no se emite aviso al superar el tope. Usar <= ~1 h a 60 Hz para p99
  válido. No usa baseline headless ni compara hashes.

En ambos modos valida `--rom` no vacío, `--frames`/`--runs` enteros positivos y
los umbrales no negativos; `--frames` solo se usa en bench/headless (en modo
interactivo/soak se valida pero se ignora). Imprime tabla Markdown y
`RESULT: PASS|WARN|FAIL` (`WARN` sale 0, `FAIL` sale 1). Opciones: `--headless`,
`--windowed`, `--rom <path>` (por defecto `target/roms/homebrew_ds_3d.nds`),
`--frames N` (600 por defecto; solo bench/headless, ignorado en modo soak),
`--soak-seconds S` (modo interactivo, máx. 86400), `--runs R` (1 por
defecto), `--skip-build`, `--no-audio`/`--no-gamepad` (reenviados a
`desktop_ui`), `--require-audio`, `--max-audio-underruns N`,
`--max-audio-latency-ms MS`, `--max-p99-ms MS`, `--max-input-p99-ms MS`
(requiere `--soak-seconds`; rechazado en bench/headless),
`--min-cadence-pct PCT` y
`-h`/`--help` (ayuda del arnés actualizada con esta regla).
También acepta `DUST_DESKTOP_UI_BIN` (binario UI, por defecto
`target/dust-desktop-ui`) y `SOAK_DESKTOP_UI_TIMEOUT` (entero positivo) como
override del timeout.

Verificación corta directa de 5 s bajo Xvfb **PASS** (~5001 ms, cadencia ~86 %
en Xvfb; hashes release 7/7 sin cambios, 3D `bc52c854...`). Es una comprobación
corta: el gate p99 sostenido a 59.8261 Hz con soak de 15–30 min en hardware real
sigue pendiente y no hay resultado long-run aún. Soak real de 60 s con PCM nulo
(`DESKTOP_AUDIO_PCM=null`) **PASS** en DS/3DS/Switch con
`--require-audio --max-audio-underruns 0 --max-audio-latency-ms 50`
(`audio_stats`: rates/rings DS 32768/4096, 3DS 32728/4091, Switch 48000/6000;
0 underruns, latencia 0 ms, wall p99 ~19–20 ms, `input->present n`=0 sin input;
el soak previo de 1 s dio `frames=0/4096`, latencia <=50 ms; `frames=N/M` es
profundidad de cola instantánea, no acumulada, por eso no hay `--min-audio-frames`).

```bash
tools/soak_desktop_ui.sh --headless --frames 120 --runs 2 --skip-build
tools/soak_desktop_ui.sh --frames 60 --skip-build --max-p99-ms 16.715
tools/soak_desktop_ui.sh --soak-seconds 5 --skip-build
tools/soak_desktop_ui.sh --soak-seconds 5 --skip-build --max-p99-ms 16.715 --min-cadence-pct 90
DESKTOP_AUDIO_PCM=null tools/soak_desktop_ui.sh --soak-seconds 60 --skip-build --require-audio --max-audio-underruns 0 --max-audio-latency-ms 50   # DS/3DS/Switch PASS (--console/--rom)
tools/soak_desktop_ui.sh --headless --frames 600 --runs 3 --skip-build
tools/soak_desktop_ui.sh --headless --frames 120 --runs 2 --no-audio --no-gamepad --skip-build
```

## `package_desktop_ui.sh`

Empaqueta el frontend Linux x86_64 `target/dust-desktop-ui` usando los templates
de `platform/linux`: salida
`target/dist/dust-blood-ui-<version>-linux-x86_64/` y `.tar.gz` con
`bin/dust-desktop-ui`, `.desktop`, icono SVG, `README.md`, `LICENSE`,
`THIRD-PARTY-NOTICES.md` e `install.sh` (incluido y verificado en el tarball; la
instalación es opcional y el binario se puede ejecutar directamente desde el
directorio extraído). Copia el binario release (o
reutiliza el existente con `--skip-build`/`--no-build`), autodetecta Blood 0.0.26
y el wrapper/sysroot local como `bench_desktop_ui.sh`, y normaliza ownership y
permisos (directorios `755`, `bin/dust-desktop-ui` e `install.sh` `755`,
docs/`.desktop`/SVG `644`); con `SOURCE_DATE_EPOCH` fija mtimes del tar/gzip.
`tools/verify_packaging_repro.sh` valida la reproducibilidad byte a byte
(umask 002/022). No bundlea
`libwgpu_native.so`: es dependencia externa del host Linux oficial; el README del
paquete documenta `LD_LIBRARY_PATH` y el riesgo de `RUNPATH` con rutas de la
máquina de build. El build completo final se validó con tarball ~1.6 MB,
contenido completo, smokes del binario extraído 7/7 (5 ROMs DS 30f con
`fb_hash=0xbc52c854787b4034` + 3DS/Switch 5f), `--diagnostics`,
`desktop-file-validate`, `install.sh --prefix ... --destdir` y `ldd` sin
`not found`; permisos normalizados y `tools/verify_packaging_repro.sh` PASS
local con umask 002/022: dos builds con `SOURCE_DATE_EPOCH` fijo producen SHA-256 y bytes idénticos (el hash varía con el binario/epoch y es una instantánea de validación, no contrato fijo). `ci_checks.sh` revalida el empaquetado Linux con un smoke end-to-end
más corto: genera un tarball `0.0.0-ci` con `--no-build`, comprueba los ficheros
requeridos del tarball (binario, `.desktop`, icono, README, licencias y
`install.sh`), extrae el binario y verifica `fb_hash=0xbc52c854787b4034` sobre
`homebrew_ds_3d.nds --headless-frames 30` antes de limpiar `target/dist-ci`.

```bash
tools/package_desktop_ui.sh --version 0.1.0
tools/package_desktop_ui.sh --skip-build --version 0.1.0 --out-dir target/dist
```

`platform/macos/package.sh` y `platform/windows/package.ps1` son templates
equivalentes para hosts macOS/Windows (no ejecutados en Linux): incluyen
`Info.plist`/`PACKAGE-README.md`/`THIRD-PARTY-NOTICES.md`/icono SVG y hooks
`codesign`/`notarytool` en macOS (`zip` + `dmg` opcional), y
`installer.nsi`/`PACKAGE-README.md`/`THIRD-PARTY-NOTICES.md` en Windows
(`zip` portable); sus README documentan prerequisites (macOS 15+ con Xcode CLT
16.3+, host Metal/AppKit sin `wgpu-native`; Windows 10/11 x64 con LLVM y VS
Build Tools, host experimental Win32/D3D12 sin `wgpu_native.dll`) y la CLI
multi-consola con smokes `--console 3ds`/`--console switch`. Los manifests
seleccionan backends C `null` portables en macOS/Windows: `desktop_audio` usa
ALSA en Linux y `null` en macOS/Windows; `desktop_gamepad` usa evdev en Linux y
`null` en macOS/Windows; `desktop_presence_ipc` usa UDS en Linux/macOS y `null`
en Windows. La compilación/runtime real en macOS/Windows sigue sin verificar, y
audio, gamepad y Discord no están disponibles en esos hosts hasta contar con
backends nativos. El skeleton Android vive en
`platform/android/` y el shim JNI se valida en host con
`packages/android_jni/build_test.sh`; el test C standalone de `desktop_gpu` se
ejecuta con `packages/desktop_gpu/build.sh` (requiere `wgpu-native` v29). El
soak de pacing/RSS se cubre en `soak_desktop_ui.sh` (arriba).

## `verify_oracle.sh`

Verifica la paridad de `target/dust-blood-bench` (C ABI/core Blood) contra la
línea base Rust congelada en `tools/golden_oracle.json` (5 ROMs homebrew DS,
30 frames, hashes `fb_hash`/`ram_hash`/`audio_hash`/`audio_samples`/
`state_hash` + metadata; incluye sha256 del binario Rust de referencia). La
verificación normal **nunca invoca ni hashea Rust** (`RUST_SHA` solo se calcula
en `--update`, que regenera el golden y muestra diff; no toca `golden_oracle.json`
en el camino normal).
Por defecto compila `target/dust-blood-bench` con Blood 0.0.26 (`--opt 3 --lto
full`) si falta o está obsoleto, genera los ROMs homebrew si faltan, autodetecta
el wrapper/sysroot local como `verify_desktop_ui.sh`, imprime `PASS`/`FAIL` por
ROM y `RESULT: PASS|FAIL` (exit 1 si hay discrepancia). Opciones: `--rom
<path>`, `--frames N` (el golden actual es de 30 frames; otro valor exige
`--update`), `--golden <file>`, `--json`, `--update`, `--skip-build`. Acepta
`DUST_BLOOD_BENCH_BIN` (binario bench, por defecto `target/dust-blood-bench`).

```bash
tools/verify_oracle.sh                      # 5 ROMs homebrew, 30 frames, sin Rust
tools/verify_oracle.sh --json               # resumen JSON
tools/verify_oracle.sh --rom target/roms/homebrew_ds.nds --frames 30
tools/verify_oracle.sh --update             # explícito; requiere rust-bench/target/release/dust-rust-bench
```

En CI, `tools/ci_checks.sh` ejecuta `verify_oracle.sh --json` con
`DUST_RUST_BENCH_BIN=/nonexistent/dust-rust-bench` para demostrar que la
verificación no depende del oráculo Rust.

## `ci_checks.sh`

Complemento de CI para lo que `blood test` no cubre: comprueba entorno Blood
(sin forzar versión exacta) y autodetección de `BLOOD_CC`/sysroot/`wgpu-native`,
sintaxis de todos los `*.sh` (`bash -n`) y `*.py` (`ast.parse`), genera ROMs homebrew si faltan,
compila/ejecuta `dust_cabi` + `test_cabi`, corre el oráculo congelado
(`verify_oracle.sh --json` con Rust inexistente), builds/humo C de
`desktop_audio` (Linux ALSA/PCM null + `test_desktop_audio_null`), `desktop_gamepad`
(`build.sh` en Linux compila/ejecuta `c/test_gamepad.c` + `c/test_gamepad_null.c`; en
no-Linux solo el test null; `build/` está en `.gitignore`), `desktop_gpu` y `desktop_gpu_integration` (si hay `wgpu-native`),
`desktop_presence_ipc` (Linux UDS smoke + `test_discord_ipc_null`; no-Linux solo `test_discord_ipc_null`), stub JNI de `android_jni`, chequeo
estático del host Android (`platform/android/check_static.py`, 12 grupos,
incluidos recursos/iconos, persistencia y capturas), chequeo estático del shell
web (`packages/wasm/web/check_static.py`, 11 grupos, caché v6 e install/update),
test runtime del servidor web (`packages/wasm/web/tests/test_server.py`),
builds y smokes Python de `desktop_gdb` y `desktop_control` (daemon real stdio/UDS/MCP/HTTP; smoke HTTP con `save_state` sin `path`/`load_state` inline DS ~10 MB base64 y 413/431; `LineFramer` 16 MiB con parse `-32700` y cierre limpio en exceso: proceso stdio sale 0 y daemon UDS sigue sirviendo; en UDS, tras `-32700`, `dust_uds_finish` hace `shutdown(SHUT_WR)` + drenado/descarte acotado newline/EOF/16 MiB/250 ms monotónica antes de `uds_close` para que el peer reciba respuesta/EOF sin `ECONNRESET`, y el smoke prueba 20 conexiones overflow + conexión sin newline estancada con timeout acotado, 10/10 ejecuciones sin resets; shortcut: seguir escribiendo más allá del tope/timeout puede resetear), build de
`desktop_control_cli` (`target/dust_desktop_control_cli`) y smoke Python E2E contra el daemon
(`packages/desktop_control_cli/tests/smoke.py <cli> <daemon> <rom>`, reutiliza/compila
`target/dust_desktop_control`; `SKIP` si faltan fuentes, daemon, ROM o `python3`), `verify_desktop_ui.sh`
(con `--skip-build` si `target/dust-desktop-ui` ya existe) y
`bench_desktop_ui.sh --headless --frames 30` (solo si el binario está compilado),
validación estática de empaquetado (`platform/check_packaging_static.py`, 9 grupos),
el smoke de empaquetado Linux (`package_desktop_ui.sh --no-build` +
verificación del tarball y del binario extraído con `fb_hash`; `SKIP` si faltan
`target/dust-desktop-ui` o `target/roms/homebrew_ds_3d.nds`) y, después del smoke,
la reproducibilidad de empaquetado (`tools/verify_packaging_repro.sh`), que se
ejecuta cuando existen el script, `target/dust-desktop-ui` ejecutable y
`platform/check_packaging_static.py` (si falta algo imprime `SKIP`).
Termina con `ci_checks: OK` y exit 0; si falta una herramienta opcional imprime
`SKIP: ...` y sigue.

Sin argumentos ejecuta la suite completa. `-h`/`--help` imprime la ayuda y sale 0
sin ejecutar comprobaciones ni efectos laterales; una opción desconocida sale con
error (exit 2). Resuelve Blood en orden `BLOOD_BIN`/`BLOOD_026_BIN` →
`/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` → `blood` en `PATH` →
`~/.blood/bin/blood`, y acepta cualquier `blood` ejecutable (no impone 0.0.26
exacta).

```bash
tools/ci_checks.sh
BLOOD_BIN=/path/to/blood tools/ci_checks.sh
tools/ci_checks.sh --help
```

## `audit_rust_migration.sh`

Auditoría F5 de solo lectura de la migración Blood-first (no compila,
no invoca Rust ni modifica archivos): cuenta componentes Rust/Cargo
(`Cargo.toml`, `.rs`/LOC, `target/` y `.git/` excluidos), paquetes Blood
(`packages/`, archivos `.blood`/LOC/tests), dominios de reemplazo frente al
manifiesto de `docs/blood-desktop-migration.md` (paquetes presentes, módulos
Rust y áreas de paridad), referencias Rust restantes en scripts Blood y
workflows CI, y validez de `tools/golden_oracle.json`. Emite tablas y
`Warnings`; con `--json` solo JSON determinista (schema
`dust-rust-migration-audit` v1). Sale 0 aunque haya findings/warnings (solo
falla si falta la raíz del repo o `packages/`).

```bash
tools/audit_rust_migration.sh
tools/audit_rust_migration.sh --json
```

En CI (`.github/workflows/blood-bench.yml`, paso `Audit Rust migration (F5 burn-down)` tras
`ci_checks`) se ejecuta siempre (no depende de Blood) y falla si falta
`tools/audit_rust_migration.sh`; lanza
`bash tools/audit_rust_migration.sh --json > target/rust-migration-audit.json`, valida el schema
`dust-rust-migration-audit`, imprime los totales de `summary` y falla si la salida JSON es
inválida. `target/rust-migration-audit.json` se sube como artefacto con los informes de bench
(`if-no-files-found: warn`).

## `packages/wasm/web/check_static.py`

Chequeo estático offline del shell/PWA web (`packages/wasm/web`), sin navegador
ni build WASM: 11 grupos — archivos requeridos (`index.html`, `app.js`, `sw.js`,
`manifest.webmanifest`, `audio-worklet.js`, `icons/icon.svg`, `README.md`,
`dust_blood.wasm` opcional) y validación estática de `server.py`,
manifest/iconos, referencias de `index.html` e IDs/controles de `app.js`
(incluye botones táctiles `data-bit`/`aria-label` y botones `Install App`/
`Update & Reload`), versión de caché (`dust-blood-v6`) y precache/ciclo de vida
de `sw.js`, cableado de la app/SW (`beforeinstallprompt`/`appinstalled`,
`updatefound`/`SKIP_WAITING`/`controllerchange`), sincronización con `README.md`,
ausencia de URLs remotas/eval/`document.write`/`innerHTML`, y sintaxis JS con
`node --check` si Node está disponible (si no, `SKIP`). Imprime `PASS`/`FAIL`/
`SKIP` por grupo y `PASS: all N static check groups passed` o falla con exit 1.
`ci_checks.sh` lo ejecuta en la sección `web host static checks (F4)`.

```bash
python3 packages/wasm/web/check_static.py
```

## `packages/wasm/web/server.py`

Dev server local solo con stdlib para el shell web (sin COOP/COEP):
`--host 127.0.0.1`, `--port 8080`, `--directory` (por defecto el directorio de
`server.py`). Sirve MIME correctos (`.wasm` `application/wasm`, `.webmanifest`
`application/manifest+json`, `.js`/`.svg`/`.json`/`.dstate`/`.sav`) con
`Cache-Control: no-store` y `X-Content-Type-Options: nosniff`; los service
workers/PWA install funcionan en `http://localhost` (producción requiere HTTPS).

```bash
python3 packages/wasm/web/server.py --port 8080
```

Runtime testing del servidor: `python3 packages/wasm/web/tests/test_server.py`
arranca `server.py` en un puerto efímero y comprueba status, MIME
(`application/wasm`, `application/manifest+json`, etc.), `Cache-Control:
no-store`, `X-Content-Type-Options: nosniff`, `HEAD`, rechazo de traversal
(403/404), 404 de ruta desconocida y apagado limpio con SIGINT. `verify_web.sh`
lo ejecuta como etapa `Web dev server tests`.

```bash
python3 packages/wasm/web/tests/test_server.py
```

E2E de navegador real: `node packages/wasm/web/tests/test_browser.mjs [wasm] [rom]`
(Node 22 sin dependencias, raw CDP) usa Brave/Chrome/Chromium (`DUST_BROWSER_BIN` o PATH);
los argumentos posicionales `[wasm]`/`[rom]` tienen precedencia sobre
`DUST_WASM`/`DUST_ROM` (por defecto `target/dust_blood.wasm`,
`target/roms/homebrew_ds.nds`; CI usa posicionales), y crea
shell/servidor/perfil/descargas temporales. Verifica service worker y control de
página, caché y precache completo, manifest/installability, reload offline tras
detener el servidor, ROM inyectado con `DataTransfer`, avance de frames,
save/load, PNG screenshot válido con nombre `dust-homebrew_ds-*` y cero
`Runtime.exceptionThrown`. Además stubea un `AudioContext`/`AudioWorkletNode`
suspendido para comprobar resume inicial acotado a 250 ms, no rearme en cargas
repetidas, alta/baja real de listeners de gesto persistentes, reintento tras
timeout pendiente de 500 ms, fallback tras rechazo y cierre/reset/reintento del
contexto si falla `addModule`; también comprueba que dos cargas de ROM
solapadas con el resume inicial pendiente comparten una única entrada/timer de
resume y una sola llamada `ctx.resume()`, con un único fallback a listeners de
gesto y limpieza posterior. Lee el endpoint CDP de `DevToolsActivePort` del
perfil (con fallback al stderr), y limpia
navegador/servidor/temporales en SIGINT/SIGTERM (exit 130/143). Un
`DUST_BROWSER_BIN` definido pero inválido/no ejecutable sale 1 aunque
`DUST_REQUIRE_BROWSER` no sea 1; sin navegador hace `SKIP` (exit 0) salvo
`DUST_REQUIRE_BROWSER=1` (exit 1). No cubre
instalación PWA real del SO, Firefox ni Safari; `verify_web.sh` lo ejecuta como
etapa `Web browser CDP E2E`.
En CI se ejecuta tras los E2E Node WASM cuando Blood está disponible con Chrome
instalado por `browser-actions/setup-chrome@v1` y `DUST_REQUIRE_BROWSER=1`
(YAML/run blocks validados localmente, Actions no ejecutadas localmente).

```bash
DUST_WASM=target/dust_blood.wasm DUST_ROM=target/roms/homebrew_ds.nds \
  node packages/wasm/web/tests/test_browser.mjs
node packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm target/roms/homebrew_ds.nds
```

## `platform/android/check_static.py`

Chequeo estático offline del host Android (`platform/android/`), solo con
`python3` (sin SDK/NDK/Gradle/Kotlin): 12 grupos — archivos requeridos, exports
JNI contra `NativeCore.kt`/C ABI, llamadas `NativeCore`/`DustCore` en
`MainActivity`/`EmulatorHost` con aridad válida, manifest/Gradle (package,
actividad, `minSdk` 28, landscape), recursos Android clásicos (XML, referencias
label/theme/icon/roundIcon, paleta Dust, `AppTheme`, strings, vector drawable e
iconos adaptativos), `sourceSets` hacia `packages/android_jni/kotlin`, bits
`BTN_*` contra `console_api.blood` (14 botones), persistencia app-private
(`filesDir/states/*.state`, battery `<rom>.sav`, escritura atómica, controles
de ciclo de vida), capturas (`filesDir/screenshots`, Bitmap PNG, nombres
saneados+timestamp, snapshot/encode en background, botón `Shot`), referencias
legacy Rust, balance Kotlin/KTS, y README/libs/orden `loadLibrary`. Imprime
`PASS`/`FAIL` por grupo y exit 1 si algo falla. `ci_checks.sh` lo ejecuta en
`android host static checks (F4)`.

```bash
python3 platform/android/check_static.py
```

## `platform/check_packaging_static.py`

Chequeo estático offline de los templates/scripts de empaquetado Linux, macOS y
Windows (`platform/`), solo con `python3` y sin builds de ningún SO: 9 grupos —
archivos requeridos por target, sintaxis `bash -n` de los `*.sh`, XML/plist
(`Info.plist` con claves/versión `@@VERSION@@`) e iconos SVG, `.desktop` Linux,
tokens requeridos en `package.ps1`/`installer.nsi`, placeholders permitidos
(`VERSION`/`ARCH`), ausencia de rutas hardcodeadas, bits ejecutables de scripts
y notas de limitación en los README. Imprime `PASS`/`FAIL` por grupo y
`RESULT: PASS (9 check groups)` o falla con exit 1; `--help` muestra la ayuda.
`tools/ci_checks.sh` lo ejecuta en `packaging static validation` (junto con
`packages/wasm/web/tests/test_server.py` en `web server runtime test`).

```bash
python3 platform/check_packaging_static.py
python3 platform/check_packaging_static.py --help
```

## `smoke_desktop_ui_interactive.sh`

Smoke interactivo F0a de `target/dust-desktop-ui` bajo un display Xvfb aislado
(`Xvfb :90..:199` con `1280x1024x24`, o re-ejecución con `xvfb-run -a` si solo
está instalado `xvfb-run`). Requisitos: `xdotool`, `Xvfb` (o `xvfb-run`) y
`python3`; si faltan imprime `SKIP` y sale 0, o `RESULT: SKIP (--strict)` y sale
2 con `--strict`. Crea un directorio temporal (`mktemp -d`) con config, log,
diagnostics, screenshots, saves y stdout/stderr, y lanza el binario con
`DESKTOP_AUDIO_PCM=null --no-audio --no-gamepad`. Ejercita F5 (quicksave),
F9 (quickload), F12 (screenshot), F2 (abrir/cerrar hub) y Escape (salida), y
comprueba `saves/quicksave.slot`, los eventos esperados del log (config, quick
save/load, screenshot, menú, exit; en no-DS las aserciones de log se limitan a
los eventos comunes), el JSON de diagnostics (`schema`
`dust.diagnostics.report`, backend `blood_ui`, console esperada según
`--console`, `frame_pacing`), que el PNG sea válido (firma, CRC, IHDR/IDAT/IEND,
zlib; 256x384 en DS) y la salida `rc=0`. Opciones: `--strict`, `--skip-build`
(aceptada por paridad; el script nunca compila), `--rom <path>`/`--rom=<path>`
(por defecto según consola: `homebrew_ds.nds`, `homebrew_3ds.3dsx` o
`homebrew_nx.nro`), `--console ds|3ds|switch`/`--console=<name>` (por defecto
`ds`, o `SMOKE_DESKTOP_UI_CONSOLE`) y `-h`/`--help` (además usa
`DUST_DESKTOP_UI_BIN` si se define y exige el binario ejecutable).
**Verificado PASS en local para DS/3DS/Switch** con el binario release actual y
Xvfb+xdotool (título/ROM/diagnostics por consola; ventana mapeada, F5 quicksave,
F9 quickload, F12 screenshot PNG 256x384 393698 bytes en DS, F2 hub
abrir/cerrar, salida limpia, log y diagnostics JSON); con presencia desactivada
`strace` confirma que no hay llamadas `socket`/`connect` a Discord. CI instala
`xdotool` y ejecuta en modo strict
`timeout 120 bash tools/smoke_desktop_ui_interactive.sh --skip-build --strict`
(DS por defecto) después del smoke headless de `desktop_ui`.

```bash
tools/smoke_desktop_ui_interactive.sh --skip-build
tools/smoke_desktop_ui_interactive.sh --strict --rom target/roms/homebrew_ds.nds
tools/smoke_desktop_ui_interactive.sh --console 3ds --strict
tools/smoke_desktop_ui_interactive.sh --console switch --strict
SMOKE_DESKTOP_UI_CONSOLE=3ds tools/smoke_desktop_ui_interactive.sh --strict
```

## `verify_packaging_repro.sh`

Requiere `target/dust-desktop-ui` ejecutable, `tools/package_desktop_ui.sh`,
`platform/check_packaging_static.py` y los templates `platform/linux/`
(falla con error si faltan). Verifica reproducibilidad byte a byte del empaquetado
Linux de `target/dust-desktop-ui`: ejecuta dos veces `tools/package_desktop_ui.sh`
con `--no-build` reutilizando el binario existente, la primera con `umask 002` y la
segunda con `umask 022`, ambas con el mismo `SOURCE_DATE_EPOCH`, y compara los
tarballs por `sha256` y `cmp` byte a byte. Valida también los ficheros esperados
y los modos del tar (directorios `755`, `bin/dust-desktop-ui` e `install.sh`
`755`, docs/`.desktop`/SVG `644`) y ejecuta
`platform/check_packaging_static.py`. Imprime `PASS`/`FAIL` por comprobación y
termina con `RESULT: PASS` o `RESULT: FAIL` (exit 1 si algo falla).

Opciones: `--version X` (por defecto `0.1.0`), `--epoch N` (por defecto
`1700000000`), `--out-dir DIR` (por defecto temporal bajo
`target/packaging-repro.*`), `--keep` (conserva salidas y logs; sin él limpia
vía trap) y `-h`/`--help`. En local se verificó `RESULT: PASS` (validación
final: tarball ~1.6 MB): ambas corridas producen bytes idénticos y el mismo
`sha256` (comparados entre ambas corridas) con permisos normalizados; el hash varía con el binario/epoch
y es una instantánea de validación, no un contrato fijo.

```bash
tools/verify_packaging_repro.sh
tools/verify_packaging_repro.sh --version 0.1.0 --epoch 1700000000 --out-dir target/repro --keep
```
