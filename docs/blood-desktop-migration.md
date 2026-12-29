# Blood-first desktop migration (referencia arquitectónica: Switchblade)

Plan para sustituir progresivamente `frontend/desktop` (Rust: `winit 0.30` + `wgpu 23` + `imgui 0.12`) por
un frontend desktop Blood sobre los núcleos `dust_ds`/`dust_ctr`/`dust_nx` usando el paquete oficial
de primera parte Blood `ui` y su host Linux, conservando el shim SDL2 actual
(`experiments/blood-dust/packages/desktop`) como fallback y benchmark hasta F5.

**Decisión clave:** Switchblade (<https://github.com/anomalyco/switchblade>) se usa **solo como
inspiración/referencia arquitectónica** (app Blood-first, host nativo delgado, servicios componibles,
tests headless, packaging). **No se copia, vendoriza ni enlaza código de Switchblade**; el host Linux
es el del paquete oficial Blood `ui` y los servicios desktop propios viven bajo
`experiments/blood-dust/packages/`. Decisión: **GO condicionado** a pasar los gates de cada fase.

## Estado actual — F0.0 completo (spike validado), F0a en progreso

- **Línea base Blood/SDL2:** `experiments/blood-dust/packages/desktop/` (`dust_desktop`) usa
  `c/sdl2_shim.c` (`SDL2`, textura `ABGR8888`, `SDL_QueueAudio`, teclado/táctil, hotkeys, save/load,
  `FRAME_INTERVAL_NS = 16_715_000` en `src/main.blood`, `--bench-frames`, salida `DESKTOP_BENCH` con
  `fb_hash`/`ram_hash`/`audio_hash`). `bench_desktop.sh` compara `blood_desktop`, `blood_headless`,
  `rust_desktop` y `rust_desktop_blood`.
- **Oráculo Rust:** `frontend/desktop/` (features `ds`, `3ds`, `switch`, `debug-views`, `gdb-server`,
  `agent-server`, `logging`, `discord-presence`, `xq-audio`, `blood-core`, `dldi`, `jit`; ver
  `frontend/desktop/Cargo.toml`).
- **Sin vendor de Switchblade:** `experiments/blood-dust/vendor/` fue eliminado, junto con
  `tools/build_switchblade_host.sh` y `tools/check_switchblade_vendor.sh`.
  `experiments/blood-dust/workspace.blood` vuelve a `members: ["packages/*"]` con toolchain
  `"0.0.26"` (último release de Blood, commit `5e39bf1df33b6f948a10ad29dc8060682bf0233d`);
  `bench.sh` y `tools/verify_all.sh` comprueban `0.0.26`.
- **Pila desktop (`experiments/blood-dust/packages/`):**
  - `desktop_ui` (`dust_desktop_ui`, entry `dust_desktop_ui.main`, binario `target/dust-desktop-ui`):
    usa el paquete oficial de primera parte Blood `ui` y `ui.tokens`, traídos por el gestor de
    paquetes de Blood:
    `Dep { name: "ui", source: .Blood, allow_ffi: true, allow_callbacks: ["blood_ui_live_relayout_cb"] }`
    y `Dep { name: "ui.tokens", source: .Blood }`. `experiments/blood-dust/package.lock` fija ambos
    a `refs/tags/v0.0.26` commit `5e39bf1d...` (más transitivos `abi`/`color`/`gpu`/`motion`/
    `ui.authority`/`ui.doc`/`ui.handoff`/`ui.render_plan`/`ui.tokens`); sin código UI vendorizado en
    el repo (caché `~/.cache/blood/v1/pkgs/...`). Se eliminaron el host SDL2 propio
    (`c/host_sdl.c`) y la mini-UI propia (antes `src/ui.blood`, `FakeHost`/`UiView`). `desktop_ui` usa
    la API oficial: `ui.Window.open(256,384,"Dust DS", ui.tokens.Theme.Dark,
    ui.SurfaceMode.Standard {})`, `ui.Scene.open<u32>`, `ui.App` (`DsView` dibuja con
    `v.stack("root", ui.Box { Fill }, |mut v| { v.image("screen", ui.Size{256,384}, s.image) })`),
    `w.step_host(app, mut sh)` y `sh.present(mut w, kind, w.wants_frame())`. El framebuffer RGBA por
    frame se sube con `sh.replace_image(image, canvas.view_of(), cw, ch)`: el host Linux oficial
    0.0.26 soporta imágenes subidas (`blood_ui_image`/`blood_linux_image`), pero los slots de textura
    externos (`blood_ui_upload_external_pixels`) siguen siendo stubs y `CAP_EXTERNAL_TEX` no se anuncia
    en Linux 0.0.26; `replace_image` es la ruta soportada hasta que llegue soporte upstream de
    texturas externas Linux (gate F0a de 0 recreaciones de textura por frame: `replace_image`
    probablemente recrea la textura de imagen cada frame y es un objetivo concreto de optimización).
    El input usa `HostEvents` oficiales vía `sh.poll_window`: `ui.engine.EV_QUIT`, `EV_KEY`/`EV_KEY_UP`
    (`ui.engine.mac_key(e.a)` + mapeo puro `button_for_key(ui.KeyIn)` a X/Z/S/A, Q/W, flechas, Enter,
    Tab; botones mantenidos por press/release), `EV_DOWN`/`EV_MOVE`/`EV_UP` con coordenadas
    `(x*16, y*16)` mapeadas a la pantalla inferior DS por `touch_from_point` puro; `Esc` sale. Bucle
    principal en Blood: CLI (`--rom`, `--headless`, `--headless-frames N`, `--bench-frames N`,
    `--no-audio`, `--no-gamepad`), `DsCore` en proceso, input determinista para bench, salida
    `DESKTOP_UI_BENCH backend=blood_ui|blood_ui_headless`, merge interactivo de teclado + gamepad
    `evdev` + táctil, audio ALSA vía `desktop_audio`, título con FPS y pacing de 16.715 ms. 11 tests
    (flags CLI/audio/gamepad, input determinista, `merge_input`, `merge_touch`, mapeo de teclas,
    mapeo táctil, contador de cadencia y vista oficial headless con
    `ui.Window.headless(ui.tokens.Theme.Dark)` + `w.step_host` verificando
    `sh.core.fb.images.len()==1`). El bucle interactivo usa ahora **hilo de emulación + triple buffer**
    (`desktop_core`, 4 tests con hilo real) e input por mutex compartido; bench/headless siguen
    deterministas y monohilo. Subida zero-copy del framebuffer contiguo vía `blood_ui_image` con
    fallback a `write_to_rgba_canvas`+`replace_image`. `DESKTOP_UI_BENCH` añade `wall_p50_ns`,
    `wall_p99_ns`, `target_interval_ns`, `on_target_frames` y `target_cadence_pct` manteniendo campos
    y hashes. Medido con Blood **0.0.26**: bench con ventana en `homebrew_ds_3d.nds` 30f →
    `backend=blood_ui emu_ms_per_frame=2.987 present_ms_per_frame=2.035 wall_ms_per_frame=5.027
    fb_hash=0xbc52c854787b4034 on_target_frames=29 target_cadence_pct=96.67` (el primer frame de
    inicialización falla la cadencia); headless en `homebrew_ds.nds` 30f ≈2.82 ms/frame emu,
    `fb_hash=0xd441745aa1af2325`. Audio/gamepad interactivos no probados en hardware real.
  - `desktop_audio`: propio, ALSA S16 estéreo 32.768 kHz, ring de 4096 frames + DRC + sleep; 4 tests
    Blood + humo C con PCM nulo OK; prototipo de la futura capa/servicio de audio.
  - `desktop_gamepad`: propio, escaneo/hotplug `evdev` `/dev/input/event*`, ejes/botones/triggers/hat;
    6 tests Blood + self-test C OK; prototipo de la futura capa/servicio de input; sin gamepad físico
    probado.
  - `desktop_core`: worker/triple buffer propio en Blood (`TripleBufferState`, `worker_main`, hilo real
    de emulación, wrapper raw `blood_ui_image`); 4 tests.
  - `desktop_control`: F2 propio, JSON-RPC 2.0 por stdio **y Unix-domain socket** (`--socket`/
    `DUST_CONTROL_SOCKET`, shim C11 `c/uds_server.c`), métodos `status`, `load_rom`, `run_frames`,
    `screenshot` PPM, `memory_read`, `reset`, `set_input`, `save_state`/`load_state` (inline base64 o
    fichero), `audio_hash`, `audio_samples`, `fb_hash`, `quit`; 11 tests + smoke Python stdio/socket.
  - `desktop_config` (F0b): secciones Paths/UI/Audio/Emulation/Input/Debug/Agent, defaults,
    overrides por juego con `Origin`, clamping, remapeo de teclas, JSON `std.json` y guardado atómico;
    10 tests.
  - `desktop_saves` (F0b): slots quick/numerados, envelope `DSLS` v1 validado, escritura atómica,
    listar/borrar/renombrar, `DsCore.save_state/load_state` (DSSV v8) y helpers de batería; 8 tests.
  - `desktop_hub` (F0b): pantallas Start Hub/Settings/Saves con el `ui` oficial, `HubApp: ui.App<Msg>`,
    reducer puro y 8 tests headless.
  - `desktop_debug` (F1): hexdump virtualizado, snapshots CPU ARM9/7, ROM, VRAM/2D Engine A/B, audio y
    desensamblador ARM básico; 10 tests.
  - `desktop_gpu` (F3): C11 standalone + `wgpu-native` v29 con presentación 256×384 (escala entera,
    letterbox, rotación 90/180/270, nearest) y escena de tiles texturizados con blending/readback
    frente a referencia CPU; test C OK; wrappers Blood compilan; aún no enlazado en `desktop_ui`.
  - `desktop_web` + WASM (F4): exportaciones WASM `dust_wasm_save_state`/`load_state` con E2E Node
    (5 ROMs homebrew `SAVESTATE_E2E ... ok=1`, cero imports); `packages/desktop_web` puro (3 tests).
  - C ABI (F4): batería DS (`set_backup`, `battery_size/read/write`, persistencia en reset/savestate) y
    audio por core (`audio_sample_rate`, `audio_channels`, `audio_sample_count`, `read_audio`);
    `test_cabi` DS/3DS/Switch OK.
- **Verificación actual:** con Blood **0.0.26**, `blood check` OK y `blood test` **285/285 PASS**;
  `tools/verify_desktop_ui.sh` **PASS 5/5** hashes homebrew; `tools/verify_all.sh --frames 30` OK
  (paridad 5/5 homebrew, WASM E2E + savestate, shell E2E); `tools/bench_desktop_ui.sh --headless`
  valida los 5 hashes; `packages/desktop_gpu/build.sh` y `test_cabi` OK. `tools/verify_desktop_ui.sh` prefiere Blood 0.0.26 en
  `/tmp/opencode/bloodtc/...` o `BLOOD_026_BIN`, si no `blood` del `PATH`. El host Linux oficial de
  Blood `ui` requiere Clang 19+ (C23 `#embed` en `pkg/ui/linux/shaders_wgsl.h`; Clang 18 falla),
  `wgpu-native` v29 y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/HarfBuzz/Fontconfig (y
  dbus/vulkan). La máquina local no tenía esos paquetes ni Clang 19, así que la verificación usó un
  Clang 19 + sysroot+wrapper local en `/tmp/opencode/llvm/bin/wgpu-clang` vía `BLOOD_CC` y
  `PKG_CONFIG_PATH` apuntando a `/tmp/opencode/sysroot/...`; `tools/verify_desktop_ui.sh` y
  `tools/verify_all.sh` autodetectan ese wrapper/sysroot si existe (exportan `BLOOD_CC`,
  `PKG_CONFIG_PATH`, `LIBRARY_PATH`/`LD_LIBRARY_PATH`). Ese wrapper es setup del entorno, no código del
  repo. `workspace.blood`, `bench.sh` y `tools/verify_all.sh` ya fijan/comprueban `0.0.26`.
- **CI (`.github/workflows/blood-bench.yml`):** define `BLOOD_CC: clang-19`, instala
  `libasound2-dev libsdl2-dev clang clang-19 lld lld-19 libharfbuzz-dev libfreetype-dev
  libfontconfig-dev libwayland-dev libxcb1-dev libxcb-randr0-dev libxkbcommon-dev
  libxkbcommon-x11-dev libdbus-1-dev libvulkan-dev wayland-protocols xvfb mesa-vulkan-drivers`,
  descarga `wgpu-native` v29.0.1.1 en `/usr/local` (`include/lib` + `ldconfig`), valida `bash -n
  tools/verify_desktop_ui.sh` y `bash -n tools/bench_desktop_ui.sh`, y añade el paso condicional
  `Build Blood desktop_ui frontend and headless smoke` que compila `dust_desktop_ui.main` en
  release, ejecuta `homebrew_ds_3d.nds --headless-frames 30` y comprueba
  `fb_hash=0xbc52c854787b4034`. Después ejecuta `tools/bench_desktop_ui.sh --headless --frames 30
  --skip-build` (tabla Markdown de los 5 homebrew + check de hashes, artefacto
  `target/desktop-ui-bench-report.md`) y un smoke con ventana bajo `xvfb-run -a`
  (`--frames 5`, `continue-on-error`, requiere Vulkan/lavapipe). Sin pasos de Switchblade.
- **Benchmark desktop_ui (`tools/bench_desktop_ui.sh`):** arnés sobre `DESKTOP_UI_BENCH` con
  `--headless`, `--rom <path>`, `--frames N`, `--runs R`, `--skip-build`, `--output markdown|json`;
  autodetecta Blood 0.0.26 y el wrapper/sysroot local como `verify_desktop_ui.sh`. Salida Markdown
  con `emu`/`present`/`wall` ms/f, p50/p99 y `fb_hash`, con check de hashes homebrew a 30 frames.
- **Pendiente F0a/F0b:** verificación de pacing p99 sostenido a 59.8261 Hz y de 0
  asignaciones/recreaciones por frame (el host oficial Linux aún no expone `CAP_EXTERNAL_TEX`;
  optimizar cuando upstream lo soporte); soak de audio <30 ms y 0 underruns durante 15–30 min;
  comparación input-to-photon frente al fallback SDL2; cablear `desktop_config`/`desktop_saves`/
  `desktop_hub`/`desktop_debug`/`desktop_control` dentro de la app `desktop_ui` y diálogos nativos.

## Referencia arquitectónica Switchblade (sin código copiado)

Switchblade se consulta solo como referencia externa. Las ideas que se adoptan se reimplementan en
Blood/C propios con tests propios; no se sincroniza ni vendoriza ningún árbol de Switchblade.

| Idea de Switchblade | Implementación en Dust |
|---|---|
| App lógica/UI/estado/render encoding/tests en Blood-first | `desktop_ui/src/{logic,main,tests}.blood`: vista `DsView` (`ui.App`) sobre el paquete oficial Blood `ui`, layout/eventos/input y loop en Blood |
| Host nativo delgado C/ObjC/Win32 para ventana/GPU/texto/OS | Host Linux oficial del paquete Blood `ui` (wgpu-native/Wayland/XCB/FreeType/HarfBuzz); futuros hosts macOS/Windows delgados sin lógica de dominio |
| Servicios componibles y tests headless | `ui.Window.headless` + `w.step_host`, `desktop_audio`, `desktop_gamepad`, `desktop_control` (`Session`/`DustSession`); servicios futuros sobre `desktop_ui` |
| Packaging | `platform/linux` + `.desktop` / empaquetado futuro macOS/Windows en F1 |

**No hay código de Switchblade en el repo:** ni `vendor/switchblade/`, ni `libgui2linux.a`, ni
paquetes `libs/ui*` de Switchblade en `workspace.blood`. El paquete `ui`/`ui.tokens` que usa
`desktop_ui` es el de primera parte de Blood (`source: .Blood`, fijado en `package.lock` a v0.0.26),
no código de Switchblade. Cualquier idea de Switchblade (por ejemplo display-lists, daemon/control o
patrones de servicios) se revisa manualmente y se implementa de forma propia en la pila Dust.

## Pila desktop y extensión

Todos los módulos son paquetes/servicios Blood propios bajo `experiments/blood-dust/packages/`; la UI
del frontend usa además el paquete oficial Blood `ui`:

| Paquete / módulo | Responsabilidad actual / futura |
|---|---|
| `desktop_ui` | Lógica de frontend (`DsView` sobre `ui.App`, `logic.blood`, `main.blood`, `tests.blood`) y dependencia del paquete oficial Blood `ui`/`ui.tokens` (`ui.Window.open`, `ui.Scene.open<u32>`, `w.step_host`, `sh.present`, `sh.replace_image` para el framebuffer RGBA, input por `sh.poll_window` con `HostEvents`) sobre su host Linux oficial. Futuro: hilo de emulación + triple buffer, vistas de config/Start Hub/debug sobre `ui`, más servicios componibles inyectados por `provide` |
| `desktop_audio` | Audio ALSA S16 estéreo 32.768 kHz, ring 4096 + DRC + sleep. Futuro: volumen, sync-to-audio, mute en fast-forward, remuestreo, micrófono y backends macOS/Windows |
| `desktop_gamepad` | `evdev` `/dev/input/event*` con hotplug, ejes/botones/triggers/hat. Futuro: remap estilo SDL y backends `GCController`/XInput/WGI |
| `desktop_control` | JSON-RPC 2.0 por stdio y UDS (`--socket`/`DUST_CONTROL_SOCKET`) con `Session`/`DustSession` (`status`, `load_rom`, `run_frames`, `screenshot` PPM, `memory_read`, `reset`, `set_input`, `save_state`/`load_state`, `audio_hash`/`audio_samples`/`fb_hash`, `quit`). Futuro: MCP y vistas debug/agente |
| `desktop_gpu` | Spike F3 propio: C11 + `wgpu-native` v29 headless quad RGBA8/BGRA8 + readback; wrappers Blood. Futuro: integrar en `desktop_ui`, device compartido/render-to-texture y backends GPU |
| `desktop_web` | Estado/input del shell en Blood puro. Futuro: WASM cero imports + host JS mínimo y Android Kotlin/JNI + `libdust_blood_core.so` |
| Futuros servicios Blood | Config/fs/diálogos, saves/savestates, debug, logging y presencia opcional como servicios componibles sobre `desktop_ui`; sin paquetes aún |
| `packages/desktop` | Fallback SDL2 y benchmark hasta F5 |

## Matriz de paridad con `frontend/desktop`

Leyenda fase: F0a ventana/textura/teclado/audio básico; F0b base producto; F1 paridad DS + hosts; F2
automatización headless; F3 GPU acelerada; F4 Android/WASM; F5 retirada Rust.

| Área | Estado en Rust (`frontend/desktop/`) | Responsabilidad Blood (propia + `ui` oficial) | Fase |
|---|---|---|---|
| Ventana/UI | `winit 0.30`, `wgpu 23`, `imgui 0.12` forks, docking/tables (`src/ui/window.rs`, `Cargo.toml`); menús Emulation/Config/Debug, título/FPS, ventana pantalla | `desktop_ui` (`DsView` sobre el paquete oficial Blood `ui`) + host Linux oficial; futuro Start Hub/config/debug sobre `ui` | F0a/F0b |
| Bucle/pacing | `src/emu.rs`: hilo emu, triple buffer, pausa/reset/stop, frame limit, fast-forward X2/X4/Max, paused limit, sync-to-audio, pasos de agente | `desktop_core` (worker + triple buffer en Blood) + `desktop_ui` interactivo; bench/headless deterministas monohilo; faltan pausa/fast-forward/restart/sync-to-audio | F0a/F1 |
| Render DS soft | `dust-soft-2d` sync/lockstep, `dust-soft-3d`; `FrameData`/`emu_api::FrameBuffer`; rotación, integer scale, full-window | `desktop_ui` + `sh.replace_image` (framebuffer RGBA, `fb_hash`/paridad píxel) | F0a |
| Render DS GPU | `dust-wgpu-2d`/`dust-wgpu-3d` threaded, `resolution_scale_shift`; `blood_gpu.rs` stream DGPU; features `3ds`/`switch` | `desktop_gpu` (`wgpu-native`, wrappers Blood); futuro render-to-texture sin readback, pixel-diff DS, SSIM PICA200/Maxwell | F3 |
| Consolas | DS por defecto; `3ds`/`switch` opcionales vía `emu-api`; Start Hub detecta extensión/metadata | `dust_ds`/`dust_ctr`/`dust_nx`; `desktop_ui`; 3DS/Switch solo bring-up software en F1 | F1 (velocidad F3) |
| Teclado/táctil | `src/input.rs`, `input/map.rs`, `Trigger` global/juego, touch bounds rotados (`ui.rs`) | `desktop_ui`: `sh.poll_window` (`HostEvents`) + mapeo puro `button_for_key`/`touch_from_point` + merge input | F0a/F0b |
| Gamepad | **Ausente** en Rust desktop (solo teclado/ratón/táctil) | `desktop_gamepad` (`evdev`/hotplug/remap) | F0a/F0b/F1 |
| Audio salida/entrada | `cpal 0.15`, ring buffer `src/audio/output.rs`, chunk, volumen, interpolación nearest/cubic, `xq-audio`, sync/mute, mic `src/audio/input.rs` | `desktop_audio` (ALSA ring + DRC); futuro controles/mic/sync | F0a salida; F0b controles/mic |
| Config | `src/config.rs` + `config/setting.rs`: global/juego, overrides/origen, secciones Paths/UI/Audio/Saves/Emulation/Input/Debug/Discord/Agent, recientes | Futuro servicio Blood de config/fs sobre `desktop_ui` | F0b/F1 |
| Saves/slots | `config/saves.rs` single/multi-slot, layout/rename/remove, `save_interval_ms`, RTC offset, include save en savestate | Futuro servicio Blood de fs/saves sobre `desktop_ui` | F0b/F1 |
| Savestates | F2/F4 quick save/load, slots con nombre, preview, incluir save, estados de agente (`ui/savestate_editor.rs`); core `DSSV v8` | `desktop_ui` + `DsCore.save_state/load_state`; futuro servicio de saves/savestates | F0b/F1 |
| Start Hub | Recientes, iconos/títulos parseados, preview/último savestate, navegación teclado, drag-drop, firmware, settings (`ui/start_hub.rs`) | `desktop_ui` sobre `ui` oficial + futuro servicio fs/diálogos | F0b/F1 |
| Vistas debug | Feature `debug-views`: ARM7/9 estado/memoria/disasm, paletas, BG maps, canales audio, DS ROM info, FS (11 vistas); `debug_views/` | `desktop_debug` (hexdump virtualizado, snapshots CPU/ROM/VRAM/audio, disasm ARM básico; 10 tests); falta UI sobre `ui` oficial | F1 |
| GDB | Feature `gdb-server`: protocolo remoto, break/watchpoints, step (`emu/gdb_server.rs`) | `desktop_control` / futuro servicio debug | F1/F2 |
| Agent | Feature `agent-server`: gRPC tonic, `gui`, control shared/agent/human, help dialog, screenshots, Get/SetConfig (`emu/agent_host.rs`) | `desktop_control` (`Session`/`DustSession` JSON-RPC stdio + UDS) → futuro MCP; adaptador gRPC opcional; UI help en F1 | F2 |
| Logging | Feature `logging`: slog term/imgui, consola buffer (`ui/log.rs`) | Futuro servicio Blood de log + panel sobre `desktop_ui` | F1 |
| Discord | Feature `discord-presence`: “Playing title”, timestamps, toggle (`ui.rs`) | Futuro servicio opcional Blood | F1/F2 |
| Updater | **No existe** en Rust desktop; Switchblade sí tiene updater (referencia, no se copia) | No reutilizar; servicio Blood separado solo si producto lo pide | fuera F0–F1 |
| Empaquetado | `platform/{linux,darwin,windows}` (`dust.desktop`, iconos, plist, iss) | `platform/linux` + `.desktop`; portar hosts macOS/Windows en F1 | F1 |
| Bench/headless | `--bench-frames`, `DESKTOP_BENCH`; `bench_desktop.sh`; SDL2 baseline Blood | `desktop_ui --bench-frames/--headless-frames` (`DESKTOP_UI_BENCH backend=blood_ui|blood_ui_headless`, headless oficial `ui.Window.headless` + `w.step_host` en tests); mantener fallback SDL2 en `bench_desktop.sh` | F0a/F2 |

## Fases y gates

- **F0.0 — Spike (completado, spike validado).** Pila desktop compilada con Blood **0.0.26**:
  `desktop_ui` usa el paquete oficial Blood `ui` (`ui.Window`/`ui.Scene`/`ui.App`/`w.step_host`/
  `sh.present`/`sh.replace_image`/`sh.poll_window`) sobre su host Linux, con lógica propia (`DsView`),
  audio ALSA propio (`desktop_audio`) y gamepad `evdev` propio (`desktop_gamepad`); ventana con
  viewport DS por imagen RGBA, tests headless oficiales y 11 tests; paridad `fb_hash` en los 5 ROMs
  homebrew (`tools/verify_desktop_ui.sh` 5/5). **Gate** de build reproducible y smoke de las 4
  piezas: cumplido.
- **F0a — Shell Linux mínimo (en progreso, mayormente completo usando el `ui` oficial de Blood).**
  Hecho: `desktop_ui` sobre el paquete oficial Blood `ui` y su host Linux, imagen RGBA por
  `sh.replace_image`, input `HostEvents` vía `sh.poll_window` (teclado incluidas teclas mantenidas,
  táctil con ratón en pantalla inferior, `Esc` sale), audio ALSA propio (`desktop_audio`), gamepad
  `evdev` propio (`desktop_gamepad`), paridad `fb_hash`, headless oficial `ui.Window.headless` +
  `w.step_host` y 11 tests; hilo de emulación + triple buffer en `desktop_core` (interactivo);
  subida zero-copy raw `blood_ui_image` con fallback; `DESKTOP_UI_BENCH` con wall p50/p99 y cadencia
  objetivo (`on_target_frames` 29/30, 96.67% en 30f). **Gates pendientes:** p99 sostenido a cadencia
  nativa DS **59.8261 Hz** (no solo media); verificación de **0 asignaciones/recreaciones por frame**
  (hasta que upstream Blood Linux soporte texturas externas, `CAP_EXTERNAL_TEX` aún no anunciado);
  latencia de audio **<30 ms** con DRC y **0 underruns en soak de 15–30 min**; latencia
  input-to-photon comparable al fallback SDL2.
- **F0b — Base de producto Linux.** Paquetes propios listos y testeados: `desktop_config` (10 tests),
  `desktop_saves` (8 tests), `desktop_hub` (Start Hub/Settings/Saves, 8 tests headless),
  `desktop_debug` (10 tests); falta cablearlos en la app `desktop_ui`, persistencia real de config,
  preview/quick save-load en UI, diálogos nativos y remap de gamepad; sin regresión de gates F0a.
- **F1 — Paridad funcional DS + hosts.** Checklist completo de la matriz para DS; tests/snapshots UI
  headless (`ui.Window.headless`/`w.step_host`) verdes; **soak de 1h con RAM plana y 0 underruns**;
  portar hosts macOS/Windows (delgados); 3DS/Switch solo bring-up/correctitud en software (sin exigir
  velocidad interactiva).
- **F2 — Control/automatización headless.** `desktop_control` → daemon Blood, socket UDS JSON-RPC,
  MCP, snapshots/screenshots, tests E2E deterministas; mantener adaptador gRPC fino solo para
  clientes congelados. **Gate:** E2E/automatización verdes contra el daemon Blood.
- **F3 — Render GPU acelerada en Blood (`wgpu-native`).** Integrar `desktop_gpu` (hoy spike C11
  standalone) en `desktop_ui`; orden: DS wgpu-2d/3d → PICA200 → Maxwell; render-to-texture
  compartido sin readback CPU. **Gates:** **pixel-diff estricto** (o tolerancia acotada por canal)
  para DS 2D/3D; **SSIM** para PICA200/Maxwell donde varían drivers/GPUs; **≥90% de FPS** del oráculo
  Rust en escenas 3D clave de DS/3DS/Switch.
- **F4 — Android/WASM 100% Blood.** `desktop_web` + plan en `docs/blood-desktop-web-android.md`:
  WASM Blood cero imports + host JS mínimo WebGL2/AudioWorklet/Gamepad; Android Kotlin/JNI +
  `cdylib` Blood (`libdust_blood_core.so`) sin reescribir UI móvil. Gates de paridad/rendimiento y
  cero imports WASM donde aplique.
- **F5 — Retirada progresiva de Rust.** Orden: `agent` → `desktop` → `emu-api`/DS → renders GPU →
  3DS/Switch; binarios Rust quedan como **oráculo congelado en CI** hasta superar cada gate. Mantener
  SDL2 como fallback hasta F5.

## Riesgos y mitigaciones

1. **Compilador Blood pre-alpha (riesgo #1).** Fijar **0.0.26** (commit
   `5e39bf1df33b6f948a10ad29dc8060682bf0233d`) y hashes de toolchain/std-store en CI;
   `workspace.blood`, `bench.sh` y `tools/verify_all.sh` ya fijan/comprueban `0.0.26`; medir build
   >100k LOC, codegen en bucles calientes y cross-compile; no actualizar sin PR dedicado.
2. **Switchblade solo inspiración.** Sin código copiado/vendorizado/enlazado: `--inspiration only:
   no Switchblade code copied; monitor upstream ideas manually`. No hay sync automático ni deriva de
   vendor; cualquier idea que se adopte se reimplementa en Blood/C propio con tests propios.
3. **Hilos y frame pacing.** Emulación en hilo separado + triple buffer + DRC; nunca `core.step()`
   dentro de paint; reloj de audio como referencia en reproducción normal; medir p99 a 59.8261 Hz y
   0 allocs/recreaciones por frame.
4. **Vistas debug densas.** La UI del paquete oficial Blood `ui` es retenida/damage-driven; virtualizar
   listas, renderizar VRAM/mapas como texturas auxiliares y refrescar a menor cadencia/bajo demanda
   para no romper el p99 de 16.7 ms.
5. **Audio y gamepad propios en hardware real.** `desktop_audio` y `desktop_gamepad` solo tienen
   tests/humo con PCM nulo y sin gamepad físico; faltan soak <30 ms/0 underruns 15–30 min, hotplug y
   pruebas input-to-photon en hardware real.
6. **Host Linux-only.** Solo el host Linux oficial del paquete Blood `ui` está verificado (requiere
   Clang 19+, `wgpu-native` v29 y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/HarfBuzz/
   Fontconfig/dbus/vulkan; en local se usó wrapper/sysroot vía `BLOOD_CC`); hosts macOS/Windows
   delgados quedan para F1 y la estrategia GPU (`wgpu-native` vs Metal/D3D12) debe decidirse antes de
   F3/F1.
7. **Dependencia del `ui` oficial y mantenimiento propio.** `desktop_ui` depende del paquete oficial
   Blood `ui`/`ui.tokens` fijado por `package.lock` (v0.0.26); actualizarlo requiere PR dedicado y
   verificar regresiones de API/host. La lógica/servicios propios (`desktop_ui/src/{logic,main}.blood`,
   audio, gamepad, control) se mantienen pequeños, con tests headless (`ui.Window.headless`/
   `w.step_host`), sin duplicar estado de dominio ni tres frontends divergentes.
8. **Shims nativos delgados.** El host Linux viene del `ui` oficial; los shims C propios (audio,
   gamepad) solo cubren ventana/GPU/texto/input/OS cuando aplica; lógica, UI y estado en Blood.
   Pruebas headless/soak en los 3 OS antes de retirar Rust.
9. **Alcance no-paridad.** Gamepad, Discord, updater y gRPC no son features del Rust desktop actual o
   son opcionales; no bloquear F1/F2 por ellas salvo decisión de producto explícita.

## Licencias

- **Switchblade:** referencia arquitectónica externa (<https://github.com/anomalyco/switchblade>);
  no se copia, vendoriza ni enlaza código, por lo que no hay código de Switchblade ni sus avisos en
  el repo.
- **Pila propia:** `desktop_ui` usa el paquete oficial de primera parte Blood `ui`/`ui.tokens`
  (`source: .Blood`, fijado en `package.lock` a `refs/tags/v0.0.26` commit
  `5e39bf1df33b6f948a10ad29dc8060682bf0233d`, caché `~/.cache/blood/v1/pkgs/...`), sin código
  vendorizado en el repo; su host Linux enlaza `wgpu-native` v29 y Wayland/XCB/xkbcommon/FreeType/
  HarfBuzz/Fontconfig. `desktop_audio` enlaza ALSA (`libasound2`, LGPL-2.1, dinámico) y pthread;
  `desktop_gamepad` usa `evdev` sin dependencias externas; el shim SDL2 de fallback
  (`packages/desktop`) enlaza SDL2 (`-lSDL2`, zlib).
- **`desktop_gpu`:** spike standalone con `wgpu-native` v29 (MIT/Apache-2.0), no enlazado en
  `desktop_ui` (que usa el host GPU del `ui` oficial); fijar versión/ABI al integrarlo.
- **Fallback/oráculo Rust:** SDL2 (zlib) en el shim Blood actual; `winit`/`wgpu`/`imgui`/`cpal`/
  `discord-rpc` (MIT/Apache-2.0 y forks fijados en `Cargo.toml`/`Cargo.lock`) permanecen solo como
  oráculo/fallback hasta F5.
- **Pin de compilador:** Blood `0.0.26` (commit `5e39bf1df33b6f948a10ad29dc8060682bf0233d`), con
  hashes de descarga y `std-store` fijados; `workspace.blood`, `bench.sh` y `tools/verify_all.sh`
  fijan/comprueban `0.0.26`.

## Verificación reproducible

```bash
# Blood 0.0.26 (o BLOOD_026_BIN; verify_desktop_ui.sh también busca PATH)
# Host Linux oficial de ui: Clang 19+, wgpu-native v29 y dev packages Wayland/XCB/xkbcommon/
# FreeType/HarfBuzz/Fontconfig/dbus/vulkan; verify_* autodetectan BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
# y sysroot /tmp/opencode/sysroot si existen (setup local, no repo).
cd experiments/blood-dust
blood check
blood test                         # 285/285 PASS
tools/verify_desktop_ui.sh --frames 30   # 5/5 ROMs homebrew, hashes fb_hash
tools/verify_all.sh --frames 30    # paridad 5/5 homebrew + WASM E2E + shell E2E
tools/bench_desktop_ui.sh --headless --frames 30 --skip-build  # tabla markdown + hashes
tools/bench_desktop_ui.sh --frames 30 --runs 3 --skip-build    # con ventana (o xvfb-run -a)

# Fallback SDL2 y benchmark actual (sin cambios)
./bench_desktop.sh --rom-homebrew --frames 30 --runs 3

# Gates a automatizar (F0a/F1/F2/F3):
# - hilo emu + triple buffer, p99 frame time a 59.8261 Hz, 0 allocs/recreaciones por frame
# - latencia <30 ms y 0 underruns de audio en soak 15-30 min; input-to-photon vs SDL2
# - fb_hash/ram_hash/audio_hash == oráculo en 5 ROMs homebrew + checkpoints comerciales
# - soak 1h (RAM plana); pixel-diff/SSIM y >=90% FPS en escenas 3D clave (F3)
```

Referencias: `frontend/desktop/`,
`experiments/blood-dust/packages/{desktop,desktop_ui,desktop_audio,desktop_gamepad,desktop_control,desktop_gpu,desktop_web,ds,common}/`,
`experiments/blood-dust/tools/`, `experiments/blood-dust/bench_desktop.sh`,
`docs/blood-desktop-web-android.md`.
