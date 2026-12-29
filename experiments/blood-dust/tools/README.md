# tools

## `verify_all.sh`

Verificación integral del laboratorio `blood-dust`: typecheck, tests, paridad
Rust vs Blood en los ROMs homebrew DS y E2E WASM en Node. No arranca servidores
en segundo plano y termina con un resumen `OK`/`FAIL` por etapa (exit code 1 si
alguna falla).

```bash
tools/verify_all.sh              # todo (30 frames por ROM, incluye WASM)
tools/verify_all.sh --skip-wasm  # sin compilación/E2E WASM
tools/verify_all.sh --frames 60  # otro número de frames por ROM
tools/verify_all.sh --quick      # 5 frames y sin WASM
```

Etapas que ejecuta (desde `experiments/blood-dust/`):

1. `blood check --all-errors`
2. `blood test`
3. `python3 tools/gen_homebrew_roms.py target/roms` (solo si faltan ROMs)
4. `blood build dust_bench_cli.main --release -o target/dust-blood-bench`
5. `cargo build --release --manifest-path rust-bench/Cargo.toml` (solo si falta el binario)
6. `python3 tools/compare_roms.py --require-all --frames $FRAMES target/roms/<rom>`
   para los 5 ROMs `homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`,
   `homebrew_ds_affine.nds` y `homebrew_ds_3d.nds` (imprime `MATCH`/`DIFF` por ROM)
7. (sin `--skip-wasm`) compila `dust_wasm`, copia el `.wasm` a
   `packages/wasm/web/dust_blood.wasm` y ejecuta:
   - `node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm`
   - `node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm`

Añade `~/.blood/bin` al `PATH` si `blood` no está disponible y exporta
`BLOOD_TOOLCHAIN=local` cuando la herramienta instalada no es `0.0.26` (el
workspace fija `0.0.26`).

## Otros scripts y benchmarks

- `gen_homebrew_roms.py`: genera los ROMs homebrew deterministas en `target/roms/`.
- `compare_roms.py`: compara hashes `ROM_RESULT` entre los harness Blood y Rust (5 ROMs homebrew DS, 2D + 3D, y ROMs reales como `ref660.nds`).
- `../bench.sh --rom-homebrew --rom-frames 30 --runs 3`: benchmark intercalado Blood vs Rust de los 5 ROMs DS homebrew con tabla combinada y puerta de paridad.
- `../bench.sh --rom-only --rom /ruta/rom.nds --rom-frames 30 --runs 3`: benchmark intercalado con verificación de paridad sobre un ROM real (p.ej. `ref660.nds` a 30/120 frames).
- `../bench_desktop.sh --rom-homebrew --frames 30 --runs 3`: comparativa de frontends desktop (Blood SDL2 vs desktop Rust vs Blood core por C ABI vs headless) con `emu`/`present`/`wall` ms/frame y `fb_hash`; en ROMs cifrados usar `--rom <rom.nds>`.

## `verify_desktop_ui.sh`

Verifica el frontend desktop Blood `packages/desktop_ui` (`dust_desktop_ui.main`,
binario `target/dust-desktop-ui`) en modo headless usando el paquete oficial de
primera parte Blood `ui`/`ui.tokens` (fijado en `experiments/blood-dust/package.lock`
a `refs/tags/v0.0.26` commit `5e39bf1d...`; caché `~/.cache/blood/v1/pkgs/...`, sin
UI vendorizada). Requiere Blood **0.0.26** (workspace fijado), el host Linux oficial
de `ui` con **Clang 19+** (C23 `#embed` en `pkg/ui/linux/shaders_wgsl.h`; Clang 18
falla), **wgpu-native v29** y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/
HarfBuzz/Fontconfig (y dbus/vulkan). Usa el compilador Blood 0.0.26 si está en
`/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` (o `BLOOD_026_BIN`), y si no, `blood`
del `PATH`; si existe el wrapper/sysroot local `/tmp/opencode/llvm/bin/wgpu-clang`
(Clang 19) y `/tmp/opencode/sysroot/...`, `verify_desktop_ui.sh` y `verify_all.sh`
lo autodetectan exportando `BLOOD_CC`, `PKG_CONFIG_PATH`, `LIBRARY_PATH` y
`LD_LIBRARY_PATH` (setup del entorno local, no código del repo). Compila el paquete y
ejecuta los 5 ROMs homebrew DS comparando `fb_hash` contra los hashes conocidos de
30 frames (o contra `target/dust-blood-bench` si se usan otros frames o `--rom`).
Imprime `PASS`/`FAIL` por ROM y `RESULT: PASS|FAIL`, con exit code 1 si hay
discrepancia o falta el binario.

```bash
tools/verify_desktop_ui.sh                    # 5 ROMs homebrew, 30 frames
tools/verify_desktop_ui.sh --frames 60        # paridad contra dust-blood-bench
tools/verify_desktop_ui.sh --rom /ruta/rom.nds --frames 30
tools/verify_desktop_ui.sh --skip-build       # reutiliza target/dust-desktop-ui
```
