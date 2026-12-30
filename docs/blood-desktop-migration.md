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

## Estado actual — F0.0 completo; F0a/F0b ampliamente completos en Linux; F1–F4 en progreso; F5 iniciada (default Blood-only / Rust opt-in, oráculo congelado)

- **Línea base Blood/SDL2:** `experiments/blood-dust/packages/desktop/` (`dust_desktop`) usa
  `c/sdl2_shim.c` (`SDL2`, textura `ABGR8888`, `SDL_QueueAudio`, teclado/táctil, hotkeys, save/load,
  `FRAME_INTERVAL_NS = 16_715_000` en `src/main.blood`, `--bench-frames`, salida `DESKTOP_BENCH` con
  `fb_hash`/`ram_hash`/`audio_hash`). `bench_desktop.sh` es Blood-only por defecto
  (`blood_desktop`, `blood_headless`); `--with-rust` (o `BENCH_WITH_RUST=1`) añade `rust_desktop`,
  `rust_desktop_blood` y `rust_headless` usando binarios Rust precompilados (no los compila; falla
  si faltan), y `--skip-rust-desktop` es alias del default Blood-only.
- **Oráculo Rust:** `frontend/desktop/` (features `ds`, `3ds`, `switch`, `debug-views`, `gdb-server`,
  `agent-server`, `logging`, `discord-presence`, `xq-audio`, `blood-core`, `dldi`, `jit`; ver
  `frontend/desktop/Cargo.toml`).
- **Sin vendor de Switchblade:** `experiments/blood-dust/vendor/` fue eliminado, junto con
  `tools/build_switchblade_host.sh` y `tools/check_switchblade_vendor.sh`.
  `experiments/blood-dust/workspace.blood` vuelve a `members: ["packages/*"]` y fija solo la toolchain
  `"0.0.26"`; `bench.sh`, `bench_desktop.sh` y `tools/verify_all.sh` exigen `0.0.26` (resuelven `BLOOD_026_BIN` → `blood` en `PATH` → `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` → `~/.blood/bin/blood`, fallan si solo hay otra versión, canonicalizan las rutas con fallback portable —un `BLOOD_026_BIN` relativo se ancla al cwd del llamador en `bench_desktop.sh`/`verify_all.sh` antes de entrar al directorio del experimento— y exportan `BLOOD_STD_STORE` canónico al resolver la toolchain local `0.0.26` salvo override del llamador).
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
    `--soak-seconds S`, `--no-audio`, `--no-gamepad`, `--config`, `--log`), `DsCore` en proceso, input determinista para
    bench, salida `DESKTOP_UI_BENCH backend=blood_ui|blood_ui_headless`, merge interactivo de teclado
    + gamepad `evdev` + táctil, audio ALSA vía `desktop_audio`, título con FPS y pacing de 16.715 ms.
    **123 tests** en `src/tests.blood` (conteo actual; incluye los tests de soak, slots de consola y overlay Hub en consolas; puede crecer con trabajo en curso). El bucle interactivo usa **hilo de emulación + triple buffer**
    (`desktop_core`, 11 tests; el flake de estrés era solo timing del test —deadline de 1.5 s bajo carga,
    corregido a guard de 10 s—, core auditado sin carrera; 11 tests OK y 20 iteraciones limpias) e input por mutex compartido; bench/headless siguen
    deterministas y monohilo. Subida zero-copy del framebuffer contiguo vía `blood_ui_image` con
    fallback a `write_to_rgba_canvas`+`replace_image`. Integrados en la app: config runtime
    (`--config`/XDG), log con sink (`--log`), input remapeable y hotkeys (`desktop_input`), Start
    Hub/Settings/Saves/Debug/Firmware (`desktop_hub`), recents y escaneo de biblioteca
    (`desktop_recents`), firmware discovery (`desktop_firmware`), quick/numbered saves con slots
    1..9, **previews v2 PNG comprimidas** y metadata (`desktop_saves`), **batería** (detección de
    backup, sidecar, autosave y flush final; 8 tests) y **capturas F12** PNG en
    `--screenshot-dir` (nombre saneado + timestamp; `sh.screenshot` con fallback `desktop_png`) y
    **`--diagnostics <path>`** (informe JSON redactado con sistema/runtime/config/rutas/pacing/resumen
    de log, escritura atómica; también en headless/bench/interactivo).
    **Multiconsola en progreso:** `--console auto|ds|3ds|switch` con autodetección por magic de
    cabecera/extensión; DS mantiene la app completa, mientras 3DS y Switch ya tienen selección
    explícita, bucle interactivo software, headless y bench deterministas, capturas F12,
    `--diagnostics`, logging de consola interactiva (`LogBuffer` con líneas config/rom/window/`ui: exit`,
    flush a `--log` y resumen de log en diagnostics) y **audio interactivo** vía `desktop_audio`
    abierto al sample rate de la sesión (DS 32768, 3DS 32728, Switch 48000; ajuste DC/gain de DS
    solo en DS), con volumen/mute/`audio.enabled`/`--no-audio`, `session.audio_samples` encolados
    tras cada step, `audio_stats` capturado antes de cerrar solo cuando están activas las métricas
    de diagnostics/soak (`--diagnostics`/`--soak-seconds`; vacío en interactivo normal) y cierre
    limpio; los bindings de teclado usan la config runtime cargada (`input.keyboard`) también en
    consolas. Quick save/load F5/F9 usa slots genéricos vía `CoreSession`+`desktop_saves`
    (DS/3DS/Switch, con preview). El overlay Hub de `desktop_hub` (Hub/recents/Settings/Saves
    gestionados/Log/Firmware) funciona también en sesiones 3DS/Switch: Settings persiste config y
    reabre audio al sample rate de la consola, Saves gestionados guardan/cargan/borran slots
    genéricos con `CoreSession`+`desktop_saves` y guard `rom_hash`, y el overlay Log sobre
    `desktop_log.LogViewer` está cableado al `LogBuffer` vía `sync_hub_log`
    (niveles/búsqueda/navegación; comparte buffer con `--diagnostics`); la entrada de texto del Log
    no colisiona con hotkeys de emulación. Mientras el Hub está abierto la emulación y el audio
    quedan pausados (`desktop_audio.set_paused`) y reanudan al cerrarlo; la sesión de consola
    siembra el ROM activo en recents con digest/consola para que los slots gestionados infieran la
    consola aunque el ROM se abra directo por ruta. Debug sigue siendo solo DS
    (`debug_supported=false` oculta Debug e ignora `OpenDebug` en consolas) y
    `launch_supported=false` deshabilita/gatea Launch en el Hub (botón deshabilitado,
    `Activate`/`LaunchRom` ignorados, no-op registrado en sesiones de consola).
    `desktop_dialogs` está cableado en la app (diálogo de ROM y selección de carpeta de biblioteca);
    `desktop_presence*` está cableado como presencia Discord opcional en el bucle DS y en las
    sesiones multi-consola (`--discord-client-id`, `DUST_DISCORD_CLIENT_ID`, `--no-presence`) con
    tests de transporte falso, sin probar contra Discord real; `desktop_cli` y `desktop_control`
    existen como paquetes pero aún no están cableados
    en `desktop_ui`. Hotkeys de fast-forward/reset/escala/fullscreen/vsync siguen siendo no-op en la app. `DESKTOP_UI_BENCH` incluye `wall_p50_ns`,
    `wall_p99_ns`, `target_interval_ns`, `on_target_frames` y `target_cadence_pct` manteniendo campos
    y hashes. Medido con Blood **0.0.26**: bench con ventana en `homebrew_ds_3d.nds` 30f →
    `backend=blood_ui emu_ms_per_frame=2.987 present_ms_per_frame=2.035 wall_ms_per_frame=5.027
    fb_hash=0xbc52c854787b4034 on_target_frames=29 target_cadence_pct=96.67` (el primer frame de
    inicialización falla la cadencia); headless en `homebrew_ds.nds` 30f ≈2.82 ms/frame emu,
    `fb_hash=0xd441745aa1af2325`. Audio/gamepad interactivos no probados en hardware real.
  - `desktop_core`: worker/triple buffer propio en Blood (`TripleBufferState`, `worker_main`, hilo real
    de emulación, wrapper raw `blood_ui_image`); 11 tests (base + estrés/concurrencia con hilo real;
    flake de estrés resuelto: era solo timing del test, deadline 1.5 s bajo carga → guard de 10 s,
    core auditado sin carrera; 11 tests OK y 20 iteraciones limpias).
  - `desktop_audio`: propio, ALSA S16 estéreo configurable al sample rate pedido (32768 DS, 32728
    3DS, 48000 Switch en `desktop_ui`), capacidad del ring = sample_rate/8 acotada a [1024, 32768]
    frames (32768→4096, 32728→4091, 48000→6000; `RING_CAPACITY_FRAMES=4096` es del modelo Blood,
    no del backend ALSA) + DRC + sleep, volumen/mute
    (rampa), stats, pause, fast-forward (silencio sin underrun) y helpers puros de sync-to-audio
    (`SyncController`, `DriftController`); 10 tests Blood + humo C (ALSA/PCM nulo en Linux y `test_desktop_audio_null`) OK. Backends
    portables: Linux enlaza `c/desktop_audio_alsa.c` (`asound`/`pthread`), macOS y Windows enlazan
    `c/desktop_audio_null.c` (open devuelve error y la UI queda muteada); sin sonido en macOS/Windows
    hasta backends nativos CoreAudio/WASAPI.
  - `desktop_gamepad`: propio, escaneo/hotplug `evdev` `/dev/input/event*`, ejes/botones/triggers/hat;
    6 tests Blood + self-tests C (evdev en Linux y `test_gamepad_null`) OK; sin gamepad físico probado. Linux enlaza `c/evdev_gamepad.c`;
    macOS y Windows enlazan `c/gamepad_null.c` (open 0, sin dispositivos); sin gamepad hasta backends
    nativos.
  - `desktop_input`: modelo puro de input (bindings por defecto, remap/merge/validación/conflictos,
    chords con modificadores, gamepad mapping/deadzone, router con edge detection); 14 tests.
  - `desktop_config` (F0b): secciones Paths/UI/Audio/Emulation/Input/Debug/Agent, defaults,
    overrides por juego con `Origin`, clamping, remapeo de teclas, JSON `std.json`, versión de schema,
    expansión/resolución de rutas XDG y recuperación con backup de ficheros corruptos; **store de
    overrides por juego** (`GameConfigKey` desde game code o ruta, claves saneadas sin traversal,
    save/load atómico, delete idempotente, listado con errores, migración/validación y precedencia
    juego > global > default); 32 tests. La app carga la config runtime para startup/logging/
    diagnostics y bindings de teclado en DS/3DS/Switch; la Settings UI/hub funciona en todas las
    consolas y persiste la config. El store/resolve de overrides por juego existe y está testeado en `desktop_config`
    (`save/load/delete/list_game_overrides`, `resolve_config_for_game`), pero `desktop_ui`/`desktop_hub`
    aún no lo llaman y no hay UI de overrides por juego.
  - `desktop_saves` (F0b): slots quick y numerados 1..9 con envelope `DSLS` v1/v2 validado, escritura
    atómica, listar/borrar/renombrar, `DsCore.save_state/load_state` (DSSV v8), helpers de batería
    (detección/config/load/save/autosave) y **previews v2** PNG comprimidas con thumbnail nearest
    (downsample sin upscale, hash validado, lee v2 stored antiguas); 37 tests.
  - `desktop_hub` (F0b): pantallas Start Hub (recents reales, búsqueda, borrar/play count + escaneo
    de biblioteca con skipped/errores/límites), Settings (config), Saves (metadata + previews),
    Debug (CPU/memoria/ROM/VRAM/audio/disasm), Firmware (refresh/rescan desde disco) y overlay Log
    sobre `LogViewer`, con `ui` oficial, `HubApp: ui.App<Msg>`, reducer puro, **accesibilidad**
    (labels/valores/selección/headings/switches/live regions/click labels) y snapshots
    deterministas; 105 tests headless (incluidos layouts de acciones con grid de 2/3 columnas a
    256x384/400x480 y fila a 1280x720). Incluye metadata/digest/consola de recents por consola,
    resolución de consola de slots desde recents/digest y labels de preview,
    `save_generic_slot_with_preview` para slots de cualquier consola y flags
    `debug_supported`/`launch_supported` para sesiones de consola (Debug oculto/ignorado y Launch
    deshabilitado/gateado: botón deshabilitado, `Activate`/`LaunchRom` ignorados/no-op).
  - `desktop_debug` (F1): hexdump virtualizado, snapshots CPU ARM9/7, ROM, VRAM/2D Engine A/B, audio,
    desensamblador ARM y **Thumb** con detección de modo, view models virtualizados y **APIs de
    edición** de memoria/registros (lectura/escritura validada por regiones, aliases hex, ARM9/7,
    cambios que afectan ejecución); 36 tests.
  - `desktop_gdb` (F1): servidor GDB RSP propio por TCP/stdio (`--port`/`--stdio`, `c/gdb_socket.c`
    solo I/O), framing/checksum/no-ack, `target.xml`, `vCont`, step/breakpoints, memoria; handshake
    compatible con GDB 15; 24 tests + `tests/smoke.py` TCP/stdio.
  - `desktop_control` (F2): JSON-RPC 2.0 por stdio, UDS (`--socket`/`DUST_CONTROL_SOCKET`), **MCP**
    (`--mcp`) y HTTP/1.1 loopback (`--http`, `/rpc`, `/health`, `/events` SSE), screenshot PPM/PNG
    (`desktop_png`), métodos de sesión `status`, `load_rom`, `run_frames`, `screenshot`,
    `memory_read`/`memory_write`, `reset`, `set_input`, `save_state`/`load_state`, `audio_hash`,
    `audio_samples`, `fb_hash`, `quit`, y **edición/debug** `register_read`/`register_write`,
    `cpu_state`, `disasm` (ARM/Thumb/auto) también expuestos como tools MCP; 51 tests + smoke Python
    del daemon real stdio/socket/MCP/HTTP. HTTP limita el body a `MAX_HTTP_BODY_BYTES` 16 MiB
    (coincide con `MAX_LINE_BYTES`/`MAX_HTTP_RESPONSE_BYTES` del cliente; 413 temprano si
    `Content-Length` >16 MiB conservando la longitud declarada como centinela) y la cabecera a
    64 KiB (431 si el fin supera 64 KiB, incluso en el mismo chunk; 65536/65537 exactos probados);
    las respuestas tempranas usan `finish` acotado (`shutdown` write + drena el body declarado,
    tope <= `MAX_HTTP_DRAIN_BYTES` (16 MiB+1), timeout 250 ms) para que el 413 en cola llegue al cliente; `LineFramer.take_final` pela
    la CR final; `LineFramer` limita cada línea a `MAX_LINE_BYTES` 16 MiB (exactos aceptados; exceso rechazado con buffer limpiado y flag `overflow`), stdio lee con scratch acotado de 4096 B (igual que UDS) y el exceso responde JSON-RPC parse error `-32700` cerrando stdio/la conexión limpiamente (el proceso stdio sale 0; el daemon UDS sigue sirviendo conexiones posteriores); en UDS, tras la respuesta `-32700`, `dust_uds_finish` hace `shutdown(SHUT_WR)` + drenado/descarte acotado (newline/EOF/16 MiB/deadline monotónica 250 ms) antes de `uds_close` para que el peer reciba respuesta/EOF sin `ECONNRESET`; el smoke prueba 20 conexiones overflow + una conexión sin newline estancada con timeout acotado y da 10/10 ejecuciones sin resets (shortcut: un cliente que sigue escribiendo más allá del tope/timeout aún puede ver reset); mantiene `MAX_STATE_BYTES` en 544 MiB; `save_state` sin `path` (~10 MB base64) sigue soportado y el smoke HTTP cubre
    `save_state` DS sin `path`/`load_state` inline restore, body completo 16 MiB+1
    con 413 y daemon sano.
  - `desktop_control_client` (F2): cliente puro JSON-RPC (requests/pending/timeout/feed) + MCP
    (initialize/tools/decoders) + HTTP/SSE parser/builders; 22 tests.
  - `desktop_control_client_ipc` (F2): transporte nativo para `desktop_control_client` vía shim C11
    UDS/TCP (connect/send/recv line/exact/HTTP con poll timeouts, EINTR, `Content-Length`, `204`,
    fallback EOF, límites 16 MiB) + `ControlTransport`/`HostTransport` y adaptadores
    `send_rpc_line`/`http_rpc`/`http_health`/`http_events`; timeout por defecto 30 s
    (`DEFAULT_TIMEOUT_MS`/`CONTROL_SOCKET_DEFAULT_TIMEOUT_MS`); si `send` devuelve
    `ERR_SOCKET`/`ERR_CLOSED`, `http_exchange` intenta un `recv_http` para exponer un 413 en cola
    (si falla, devuelve el error de send original); 11 tests Blood con `FakeTransport` +
    smoke C con servidores UDS/TCP falsos. E2E real client↔daemon cubierto con
    `desktop_control_cli` contra `dust_desktop_control` (UDS/HTTP) vía
    `packages/desktop_control_cli/tests/smoke.py`, ejecutado por `tools/ci_checks.sh`
    (el daemon mantiene además su smoke Python real stdio/UDS/MCP/HTTP).
  - `desktop_control_cli` (F2): CLI one-shot sobre `desktop_control_client_ipc` (transporte
    `--socket`/`DUST_CONTROL_SOCKET` o `--http <port>`, salida JSON pretty/compact, errores RPC con
    exit no-cero) con comandos status/load-rom/run-frames/reset/set-input/memory-read/write/
    register-read/write/disasm/save-state/load-state/screenshot/fb-hash/audio-hash/audio-samples/
    quit; 9 tests con transporte falso; E2E real UDS/HTTP vía `tests/smoke.py` en `ci_checks.sh`.
  - `desktop_recents` (F1): parseo de ROM/metadata DS/3DS/Switch, persistencia JSON atómica, rutas
    XDG/default, escaneo de directorios con filtros y merge/bootstrap; 31 tests.
  - `desktop_firmware` (F1): discovery/validación/resolución de BIOS7/BIOS9/firmware con aliases y
    requisitos; 10 tests. Nota: el core DS aún usa HLE BIOS y firmware por defecto; `FirmwareSet`
    queda listo para un loader futuro.
  - `desktop_log` (F1): ring buffer acotado, filtros/búsqueda/contadores y sink de fichero con
    rotación/truncado; **modelo `LogViewer`** virtualizado (ventana, scroll/página, selección,
    filtro por nivel/tag, query editable, export texto/JSONL, refresh/sync/clear); 23 tests.
  - `desktop_diagnostics` (F1): modelo puro de informe diagnóstico (SystemInfo/RuntimeInfo/pacing,
    campos/secciones ordenadas, redacción de rutas/usuario/claves sensibles, render texto+JSON
    determinista, resumen/contexto de logs y escritura atómica); 20 tests; cableado en
    `desktop_ui --diagnostics`.
  - `desktop_png` (F1/F2): encoder/decoder PNG puro (deflate stored + **fixed-Huffman LZ77** con
    fallback a stored si no comprime, decoder acepta ambos; CRC/Adler) y helpers BGRA/ABGR/framebuffer;
    18 tests.
  - `desktop_dialogs` (F1): modelo/builders/parsers puros de diálogos nativos (zenity, kdialog,
    osascript, PowerShell) + capa opcional de ejecución por argv (`runner.blood`, `ProcessRunner`/
    `FakeRunner`, timeout, spawn fail/timeout); 24 tests con proceso Linux real vía wrapper temporal;
    cableado en `desktop_ui` para diálogo de ROM y selección de carpeta; ejecución macOS
    `osascript`/Windows PowerShell solo builder-tested; `host_env` hace fallback a
    `std.os.target` si faltan `OS`/`OSTYPE`.
  - `desktop_cli` (F1): modelo puro reutilizable de opciones/entorno CLI (`--rom`, `--console`,
    `--config`, `--log`, `--screenshot-dir`, `--diagnostics`, `--scale`, `--fullscreen`, `--vsync`,
    frames de bench/headless, fallbacks `DUST_*` incluido `DUST_DIAGNOSTICS` y paridad de parseo con
    `desktop_ui` también para `--diagnostics`); 37 tests; no cableado en la app (que mantiene su
    parser propio).
  - `desktop_presence` (F1) y `desktop_presence_ipc`: protocolo Discord IPC puro (frames, handshake,
    activity JSON, `UpdateGate`) 15 tests; shim C11 UDS + `Connection` + `PresenceService`/
    `PresenceRunner` (estado, handshake timeout, ping/pong, backoff/retry cap, actividad throttleada,
    disabled no-op, `FakeTransport`/`HostTransport`) 18 tests + C: Linux ejecuta smoke UDS/pthread y `test_discord_ipc_null`; no-Linux solo `test_discord_ipc_null`. `c/discord_ipc.c` se enlaza
    en Linux y macOS; Windows enlaza `c/discord_ipc_null.c` (sin presencia Discord). Cableado opcional en
    `desktop_ui` (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`) con tests de
    transporte falso; sin probar contra Discord real.
  - `desktop_console` y `desktop_console_ui` (F1): sesión headless uniforme DS/3DS/Switch y adaptador
    `ui` (`ConsoleView`/`ConsoleUiState`, render software) para bring-up multi-consola; 13 + 7 tests;
    expone `audio_sample_rate` por consola (32768/32728/48000) y `rom_hash` determinista; `desktop_ui`
    ya usa el adaptador para modos 3DS/Switch (interactivo/headless/bench).
  - `desktop_gpu` (F3): prototipos C11 standalone + `wgpu-native` v29 headless (2D: fullscreen/tiles/
    BG tilemap/BG affine/OBJ/composite; 3D: solid/textured/paletted/fog/edge/scene multi-capa) con
    referencia CPU y pixel-diff; suite C con **310 checks PASS de núcleo GPU**; host shim expuesto
    a declaraciones/wrappers FFI de Blood (`dust_gpu_host_create/destroy/present_rgba_u32/last_error`
    con guard puro de longitud de slice fuente, 1 test VM) y 49 checks host shim (30 positivos +
    19 rechazos) en `desktop_gpu_integration`; wrappers Blood compilan; **no enlazado en
    `desktop_ui`**. `desktop_gpu_integration`: gate headless real con C
    ABI como oráculo + present path de `desktop_gpu`, **5/5 ROMs homebrew, 160 casos de presentación
    pixel-exactos** (32/ROM: rotaciones 0/90/180/270, escalas 1x/2x, RGBA8/BGRA8 origen/destino,
    letterbox) + 5 checks de preservación de hash a 1x + **49 checks del host shim (30 positivos +
    19 rechazos)**; no integrado en el runtime `ui` oficial. **Bloqueo de cableado runtime:** el
    host shim renderiza offscreen con readback CPU; el host Linux oficial de Blood `ui` 0.0.26 no
    anuncia `CAP_EXTERNAL_TEX`, deja los uploads de texturas externas como stubs y recrea textura
    en cada upload de imagen raw. Un present zero-copy/zero-recreate real queda bloqueado upstream
    (`ui` Linux: texturas externas/shared-device/textura reutilizada + API same-device en
    `desktop_gpu`); `desktop_ui` sigue con upload software de UI. Un opt-in interino por roundtrip
    CPU añadiría un segundo dispositivo WGPU/readback y seguiría recreando texturas UI, así que no
    se adopta.
  - `desktop_web` + WASM (F4): `dust_wasm_save_state`/`load_state` (two-phase), `main_ram`, batería DS
    (`set_backup`/`backup_kind`/`battery_size`/`battery_read`/`battery_write`), E2E Node sobre 5 ROMs
    (`SAVESTATE_E2E ... ok=1`, `battery=1`, cero imports); `desktop_web` puro (19 tests) con
    `ShellState`/`WebController`/input packet 17 B; shell JS con gamepad/táctil en pantalla,
    savestate UI, drag-drop de ROM/.dstate/.sav, controles de batería (importar/descargar/limpiar
    `.sav`), botón Screenshot PNG del canvas, `server.py` (dev server local con MIME correctos y
    `no-store`, sin COOP/COEP), live region, layout móvil safe-area y **PWA/offline**
    (`manifest.webmanifest`, `sw.js` cache-first de shell+wasm con caché `dust-blood-v6`, icono
    SVG y botones Install App/Update & Reload vía `beforeinstallprompt`/`appinstalled` y
    `updatefound`/`SKIP_WAITING`/`controllerchange`), cubierto por `run_e2e_wasm_rom.mjs`
    (`SHELL_E2E`/`SHELL_STATE_E2E`, screenshot con `toBlob`/`toDataURL` y
    `preserveDrawingBuffer`, batería/import-export/drop y PWA install/update),
    `packages/wasm/web/check_static.py` (11 grupos estáticos en CI) y el E2E
    raw-CDP real `packages/wasm/web/tests/test_browser.mjs` (Chromium/Brave/Chrome
    en shell/servidor/perfil temporales: service worker, caché y todos los assets
    precacheados, manifest/installability, reload offline, carga de ROM vía
    `DataTransfer`, frames, save/load, PNG screenshot (nombre `dust-homebrew_ds-*`
    verificado) y cero excepciones no capturadas; `test_browser.mjs` lee CDP de
    `DevToolsActivePort` con fallback a stderr y limpia navegador/servidor/temporales
    en SIGINT/SIGTERM (exit 130/143); `audioCtx.resume()` acotado a 250 ms con timer
    limpiado en `finally`; si sigue suspendido tras la carrera instala listeners
    persistentes de gesto (`pointerdown`/`keydown`/`touchstart`) con scope de contexto,
    resume deduplicado por contexto, limpieza de timers, reintento entre gestos con espera
    acotada de 500 ms y tokens de intento para que una promesa pendiente no bloquee
    gestos futuros, listeners retirados al pasar a running/reemplazo de contexto/fallo
    de `addModule`; reset/freeCore del core conservan el contexto de audio y los listeners
    para replay, sin rearme en cargas repetidas de ROM; si falla `addModule`/worklet se resetean
    `audioCtx`/`audioNode` y se cierra el contexto fallido para reintento;
    `test_browser.mjs` stubea `AudioContext`/`AudioWorkletNode` suspendidos y
    comprueba resume inicial acotado, no rearme en carga repetida, alta/baja real
    de listeners de gesto, reintento tras timeout pendiente de 500 ms, fallback
    tras rechazo y cierre/reset/reintento ante fallo de `addModule`; el autoplay
    real con gesto en Safari/Firefox sigue manual/sin verificar). En CI,
    tras los E2E Node WASM y condicionado a
    Blood disponible, `Setup Chrome for WASM browser CDP E2E`
    (`browser-actions/setup-chrome@v1`, `install-dependencies: true`) y
    `Run Blood WASM browser CDP E2E` ejecutan
    `DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs
    target/dust_blood.wasm target/roms/homebrew_ds.nds` desde
    `experiments/blood-dust` con `DUST_BROWSER_BIN` del output `chrome-path`;
    YAML/bloques run validados localmente, Actions no ejecutadas localmente.
  - Android (F4): `packages/android_jni` (shim JNI C11 + `NativeCore.kt`/`DustCore` sobre C ABI;
    host stub tests OK) y `experiments/blood-dust/platform/android` (skeleton Gradle clásico
    `MainActivity`/`EmulatorHost`: SurfaceView, touch 12-bit/teclado/gamepad, hilo emu, `AudioTrack`,
    overlay de estado, quick save/load teclas de volumen, botón `Shot`/capturas PNG en
    `filesDir/screenshots`, recursos Android clásicos (tema/paleta/iconos adaptativos), persistencia
    app-private de savestates `filesDir/states/*.state` + battery `<rom>.sav` autosave/flush;
    chequeo estático `check_static.py` 12/12 en CI) y driver `build_apk.sh` (`--help`, parseo
    estricto de argumentos, `--check` preflight offline solo hosts Linux x86_64/macOS
    arm64/x86_64 con Windows rechazado limpiamente; tokens de versión release exactos:
    Blood 0.0.26 aunque `BLOOD_TOOLCHAIN=local`, JDK 17+ y Gradle 8.9+ para AGP 8.7.3,
    rechazando prerelease/sufijos; NDK API 28 LLVM con selección portable de versión; SDK exacto
    `platforms/android-35/android.jar` + `build-tools/35.0.0/aapt2`; JDK desde `JAVA_HOME`
    canonicalizado, `/usr/libexec/java_home -v 17+` en macOS o fallback `javac` con marcadores
    `release`/`bin/java`/`bin/javac` y `/usr` rechazado; Gradle probado con el JDK seleccionado
    en `JAVA_HOME`/`PATH`; herramientas del `PATH` canonicalizadas absolutas; default/`--build`
    `dust_cabi` arm64 cdylib + `dust_jni.c` NDK clang con
    `-Wl,--no-undefined -Wl,-z,max-page-size=16384` —alineación 16 KB del `.so` core aún
    depende del linker de Blood— + Gradle `:app:assembleDebug`, `--out-dir`; build puede
    necesitar red para deps de Gradle; `MISSING_PREREQUISITES` limpio, crea target/`jniLibs`
    solo tras pasar el preflight, fixtures sintéticos `READY`/negativos y `--build --out-dir`
    falsos verificados, `tools/verify_android.sh` PASS; `.gitignore` de `platform/android`
    cubre `app/build/`, `app/src/main/jniLibs/`, `.gradle/` y `local.properties`); APK real no
    construido en este entorno (faltan NDK/JDK/SDK/Gradle).
  - Empaquetado (F1): `platform/linux` + `tools/package_desktop_ui.sh` (tar.gz Linux x86_64 con
    `bin/dust-desktop-ui`, `.desktop`, icono SVG, `README.md`, `LICENSE`, `THIRD-PARTY-NOTICES.md` e
    `install.sh`; instalación opcional). Build completo final validado: tarball ~1.6 MB, contenido
    del tarball, smokes del binario extraído 7/7 (5 ROMs DS 30f con `fb_hash=0xbc52c854787b4034` +
    3DS/Switch 5f), `--diagnostics`, `desktop-file-validate`, `install.sh --prefix ... --destdir`
    y `ldd` sin `not found`; permisos normalizados (directorios `755`, `bin/dust-desktop-ui` e
    `install.sh` `755`, docs/`.desktop`/SVG `644`). `tools/verify_packaging_repro.sh` **PASS**
    local: dos builds con `umask 002`/`022` y el mismo `SOURCE_DATE_EPOCH` producen tarballs de
    ~1.6 MB idénticos byte a byte (mismo SHA-256 y bytes en dos builds con umask 002/022 y `SOURCE_DATE_EPOCH`
    fijo; el hash varía con el binario/epoch y es una instantánea de validación, no un contrato fijo). `libwgpu_native.so` es
    dependencia externa no bundleada y el riesgo de `RUNPATH` con rutas de la máquina de build está
    documentado en `platform/linux/README.md`.
    `tools/ci_checks.sh` mantiene el smoke del contenido del tarball y del binario extraído
    (`fb_hash=0xbc52c854787b4034`). `platform/macos` (`package.sh`, `Info.plist`, `PACKAGE-README.md`,
    `THIRD-PARTY-NOTICES.md`, icono SVG, zip/dmg opcional, hooks codesign/notarytool; host oficial
    `ui` AppKit/Metal sin `wgpu-native`, requiere macOS 15+/Xcode CLT 16.3+) y `platform/windows`
    (`package.ps1`, `installer.nsi`, `PACKAGE-README.md`, `THIRD-PARTY-NOTICES.md`; host experimental
    Win32/D3D12 sin `wgpu_native.dll`, requiere Windows 10/11 x64, LLVM y VS Build Tools) son
    scripts/templates con CLI multi-consola documentada (smokes 3DS/Switch; hashes headless 5f
    validados en CI `0x119d609d8730178c`/`0x52bda05e66a4a325`), no ejecutados en macOS/Windows (solo
    checks estáticos en Linux, sin compilación/runtime real en esos OS). Los paquetes ya tienen
    backends portables para compilar/chequear: `desktop_audio` y `desktop_gamepad` enlazan stubs
    null en macOS/Windows (`c/desktop_audio_null.c`, `c/gamepad_null.c`) en vez de ALSA/evdev (Linux
    sigue con los backends reales), `desktop_presence_ipc` enlaza `c/discord_ipc.c` en Linux/macOS y
    `c/discord_ipc_null.c` en Windows, y `desktop_dialogs` hace fallback a `std.os.target` si faltan
    `OS`/`OSTYPE`. Sin sonido/gamepad en macOS/Windows hasta backends nativos
    CoreAudio/WASAPI/gamepad; los null stubs permiten compilar/chequear, no equivalen a soporte de
    audio/gamepad. Índice de paquetes:
    `experiments/blood-dust/packages/README.md`.
  - C ABI (F4): batería DS (`set_backup`, `battery_size/read/write`, persistencia en reset/savestate) y
    audio por core (`audio_sample_rate`, `audio_channels`, `audio_sample_count`, `read_audio`);
    `test_cabi` DS/3DS/Switch OK.
- **Verificación actual:** con Blood **0.0.26**, `blood check --all-errors` OK, `blood lint` con
  **0 hallazgos** en los paquetes tocados/nuevos de la migración (`desktop_*`, `wasm`,
  `android`/`platform`) y **232 preexistentes** en el resto del workspace (`ds` 162, `ctr` 28,
  `nx` 26, `desktop` legacy 13, `bench-cli` 1, `common` 1, `nx_jit` 1); `blood test` completo
  verificado: **938/938 passed** (listed/picked=938, executed=610, cached=328, failed=0,
  skipped=0, refused=0). Las fuentes contienen **938 bloques `test`** (`ds` 176, `desktop_ui` 123,
  `desktop_hub` 105, `desktop_saves` 37, `desktop_console` 13, `desktop_gpu` 1,
  `desktop_control` 51, `desktop_dialogs` 24).
  `tools/verify_desktop_ui.sh`
  **PASS 7/7** por defecto (5 ROMs homebrew DS 30f + 3DS/Switch 5f con
  `backend=blood_ui_headless`, hashes `0x119d609d8730178c`/`0x52bda05e66a4a325`);
  `--skip-consoles` omite 3DS/Switch y mantiene **PASS 5/5** DS; `--rom` sigue
  verificando un único ROM contra `dust-blood-bench`; `tools/verify_all.sh --frames 30` OK
  (Blood-only por defecto: oráculo congelado + WASM E2E + savestate + shell E2E + `desktop_gpu`
  C core (310 checks) + `desktop_gpu_integration` (5/5 ROMs, 160 casos, 49 checks host shim);
  11 filas de resumen sin `--skip-*`, con `Rust parity SKIP`; la paridad legacy 5/5 homebrew vs
  Rust requiere `--rust-parity` o `DUST_VERIFY_RUST=1`);
  `tools/bench_desktop_ui.sh --headless` valida los 5 hashes;
  `tools/soak_desktop_ui.sh` soporta modo bench (`--bench-frames` no duerme pacing) y soak interactivo
  con `--soak-seconds S` (entero positivo <=86400; `desktop_ui` y arnés rechazan >86400 y
  combinaciones con headless/bench; `desktop_ui` mide periodos reales, pacing por deadline
  absoluto, auto-exit y muestras capadas a 262144; `soak_desktop_ui.sh` hace `unset
  DUST_DISCORD_CLIENT_ID`, pasa `--no-presence`, aísla `HOME`/`XDG_CONFIG_HOME`/cwd por corrida
  —sin limpiar `XDG_DATA_HOME`/`XDG_STATE_HOME`—, valida `SOAK_DESKTOP_UI_TIMEOUT` como entero
  positivo (por defecto S+60 s, 300 s en bench), parsea `DESKTOP_UI_SOAK` exigiendo frames>0,
  duración razonable (>=95 % o S−1 s, el mayor, y <=min(S+5 s, timeout)), `target_interval_ns`>0 e
  `input_to_present_samples/p50_ns/p99_ns` (antes de `audio_stats`, todos o ninguno numéricos) y
  `audio_stats` campo a campo (`frames=N/M`, enteros no negativos para `underruns`/`overflows`/`dropped`/`latency_ms`/`rate`,
  enteros con signo para `volume_milli`/`drift_ppm`, flags 0/1; campos
  desconocidos/malformados fallan con detalle; vacío solo válido sin gates de audio),
  gates `--require-audio`/`--max-audio-underruns N`/`--max-audio-latency-ms MS` (entero, usa
  `latency_ms`; los tres exigen `--soak-seconds`, rechazan `--no-audio` y fallan si `audio_stats`
  está vacío —audio no habilitado/abierto—; `--require-audio` no exige `frames>0` porque
  `frames=N/M` es profundidad de cola instantánea, no acumulada; bench/headless rechaza gates de
  audio; no existe `--min-audio-frames`),
  valida `--max-p99-ms`/`--max-input-p99-ms`/`--min-cadence-pct` como números no negativos no
  vacíos y los aplica (`--max-p99-ms` se aplica a wall p99 en bench y soak; `--max-input-p99-ms`
  exige `--soak-seconds`, se rechaza en bench/headless y falla si falta el p99 o lo excede; ayuda
  del arnés actualizada); la tabla añade
  `input->present n` y `input->present p50/p99 ms`; `SOAK_SAMPLE_CAP=262144` es un prefijo
  (~72.8 min a 60 Hz, ~18.2 min a 240 Hz): pasado el tope siguen contando la
  corrida completa `frames`, totales wall, `wall_ms_per_frame`, `fps_mean`, `on_target_frames`,
  `dropped_frames` y `cadence_pct`, mientras que percentiles (wall/present/input-to-present
  p50/p99 y `fps_p50`/`fps_p99` derivados) y el vector/contador `input_to_present_samples`
  (columna `input->present n`) solo cubren el prefijo, sin aviso al superar el tope
  (usar <= ~1 h a 60 Hz para p99 válido);
  el sidecar de batería `<rom>.sav` junto al ROM no se aísla ni copia entre corridas);
  soak real de 60 s con PCM nulo (`DESKTOP_AUDIO_PCM=null`) **PASS** en DS/3DS/Switch con
  `--require-audio --max-audio-underruns 0 --max-audio-latency-ms 50` (`audio_stats`:
  rates/rings DS 32768/4096, 3DS 32728/4091, Switch 48000/6000; 0 underruns, latencia 0 ms,
  wall p99 ~19–20 ms, `input->present n`=0 sin input; cola instantánea, sin gate de frames
  mínimos; antes 1 s PASS con `frames=0/4096`, 0 underruns, latencia <=50 ms; `audio.enabled=true`);
  verificación corta directa de 5 s
  bajo Xvfb **PASS** (~5001 ms, cadencia ~86 % en Xvfb, hashes release 7/7 sin cambios, 3D
  `bc52c854...`), pero sin ejecución sostenida 15–30 min/hardware (`DESKTOP_UI_SOAK` no es aún el
  gate p99 sostenido a 59.8261 Hz; no hay resultado long-run);
  `tools/smoke_desktop_ui_interactive.sh` **PASS** con el binario release actual en local con
  Xvfb+xdotool para DS/3DS/Switch (selector `--console ds|3ds|switch` o
  `SMOKE_DESKTOP_UI_CONSOLE`, por defecto `ds`; título/ROM/diagnostics por consola; en no-DS las
  aserciones de log se limitan a eventos comunes; ventana mapeada, F5 quicksave, F9 quickload,
  F12 screenshot PNG 256x384 393698 bytes en DS, F2 hub abrir/cerrar, salida limpia, log y
  diagnostics JSON); con presencia desactivada `strace` confirma que no hay llamadas
  `socket`/`connect` a Discord;
  `packages/desktop_audio/build.sh`, `packages/desktop_gamepad/build.sh`, `packages/desktop_gpu/build.sh`,
  `packages/desktop_gpu_integration/build.sh` (5/5 ROMs, 160 casos, 5 hashes 1x, 49 checks host shim: 30 positivos + 19 rechazos),
  `packages/desktop_presence_ipc/build.sh`, `packages/desktop_control_client_ipc/build.sh`, `test_cabi`,
  `android_jni/build_test.sh`, `platform/android/check_static.py` (12 grupos estáticos, incluidos
  recursos/iconos, persistencia y capturas), `packages/wasm/web/check_static.py` (11 grupos,
  incluida la caché v6 y el cableado install/update), el test runtime del servidor web, la
  validación estática de empaquetado (9 grupos), los smokes Python reales de
  `desktop_gdb`/`desktop_control`/`desktop_control_cli` (build del CLI + E2E cliente↔daemon
  UDS/HTTP) y el smoke de empaquetado Linux están en `tools/ci_checks.sh`;
  `tools/verify_web.sh` (build WASM + E2E + `check_static` + `test_server` + E2E
  navegador raw-CDP `test_browser.mjs`; etapa de navegador `SKIP` distinto de `OK`
  si no hay Chromium salvo `DUST_REQUIRE_BROWSER=1`; `--skip-build` respeta
  `DUST_WASM`/`DUST_ROMS_DIR` del llamador y el modo build usa rutas frescas de
  `target/`; fallo de generación de ROMs imprime `RESULT: FAIL` normal; verificado:
  Brave directo PASS, `verify_web.sh --skip-build` PASS, PATH sin navegador `SKIP`
  PASS, `DUST_REQUIRE_BROWSER=1` FAIL, rutas `DUST_WASM`/ROM personalizadas PASS,
  fallo de ROM forzado `RESULT: FAIL` y limpieza SIGTERM exit 143 sin restos; CI la
  ejecuta tras los E2E Node WASM con `browser-actions/setup-chrome@v1` y
  `DUST_REQUIRE_BROWSER=1` cuando Blood está disponible, YAML/bloques run
  validados localmente, Actions no ejecutadas localmente) y
  `tools/verify_android.sh` (stub JNI + artefactos C ABI + `platform/android/check_static.py` +
  sintaxis/`--help`/`--check` de `build_apk.sh`, `SKIP` de `--check` si faltan SDK/NDK/JDK/Gradle,
  offline) son los verificadores F4 dedicados; `platform/android/build_apk.sh
  --check` valida prerequisitos offline (hosts Linux x86_64/macOS, Windows rechazado; versiones
  release exactas Blood/JDK/Gradle y fallback JDK macOS `/usr/libexec/java_home -v 17+`/marcadores; fixtures
  sintéticos `READY`/negativos y `verify_android.sh` PASS), pero el APK real no se construyó
  aquí (faltan NDK/JDK/SDK/Gradle); build puede necesitar red.
  `tools/verify_oracle.sh` verifica los 5 ROMs homebrew (30 frames) contra
  `tools/golden_oracle.json` sin invocar ni hashear Rust (`RUST_SHA` solo se calcula en
  `--update`, manual, que no modifica el golden en verificaciones normales);
  `ci_checks.sh` lo prueba además con `DUST_RUST_BENCH_BIN=/nonexistent/...`. `tools/verify_desktop_ui.sh`
  (igual que `verify_oracle.sh`, `soak_desktop_ui.sh`, `package_desktop_ui.sh` y `bench_desktop_ui.sh`)
  resuelve Blood así: usa `BLOOD_026_BIN` si está definido (si no es ejecutable falla, sin fallback),
  si no `/tmp/opencode/bloodtc/.toolchain/0.0.26/blood` si es ejecutable, y si no `blood` del `PATH`;
  no valida la versión ni usa `~/.blood`. El host Linux oficial de
  Blood `ui` requiere Clang 19+ (C23 `#embed` en `pkg/ui/linux/shaders_wgsl.h`; Clang 18 falla),
  `wgpu-native` v29 y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/HarfBuzz/Fontconfig (y
  dbus/vulkan). La máquina local no tenía esos paquetes ni Clang 19, así que la verificación usó un
  Clang 19 + sysroot+wrapper local en `/tmp/opencode/llvm/bin/wgpu-clang` vía `BLOOD_CC` y
  `PKG_CONFIG_PATH` apuntando a `/tmp/opencode/sysroot/...`; `tools/verify_desktop_ui.sh`,
  `tools/bench_desktop_ui.sh`, `tools/ci_checks.sh` y `tools/verify_all.sh` autodetectan ese
  wrapper/sysroot si existe (exportan `BLOOD_CC`, `PKG_CONFIG_PATH`, `LIBRARY_PATH`/
  `LD_LIBRARY_PATH`). Ese wrapper es setup del entorno, no código del repo. `workspace.blood`,
  `bench.sh`, `bench_desktop.sh` y `tools/verify_all.sh` ya exigen `0.0.26` (fallan si no
  resuelven 0.0.26; canonicalización portable y `BLOOD_STD_STORE` canónico para la toolchain local).
- **CI (`.github/workflows/blood-bench.yml`):** **Blood-only por defecto** (ci_checks con oráculo
  congelado + bench_desktop_ui + WASM/desktop); `workflow_dispatch` tiene el input booleano
  `rust_parity` (default `false`) y solo con `rust_parity=true` se ejecutan toolchain/caché/build
  Rust, verificación del harness Rust y los pasos legacy Blood vs Rust (`bench.sh --with-rust` y
  `compare_roms.py`). El job env solo define
  `BLOOD_TOOLCHAIN: local`; `BLOOD_CC: clang-19` se define por paso únicamente en
  `Blood typecheck and unit tests`, `Build Blood desktop_ui frontend and headless smoke` y
  `Run supplementary desktop package and C checks`. Cachea `~/.blood` con clave
  `blood-toolchain-0.0.26-...` y el paso `Verify Blood toolchain version` falla si
  `blood --version` no es `0.0.26`. Instala
  `libasound2-dev libsdl2-dev clang clang-19 lld lld-19 libharfbuzz-dev libfreetype-dev
  libfontconfig-dev libwayland-dev libxcb1-dev libxcb-randr0-dev libxkbcommon-dev
  libxkbcommon-x11-dev libdbus-1-dev libvulkan-dev wayland-protocols xvfb xdotool
  mesa-vulkan-drivers`, descarga `wgpu-native` v29.0.1.1 en `/usr/local` (`include/lib` +
  `ldconfig`), valida en fail-fast con `bash -n` los 24 scripts shell del experimento (incluidos los 7
  `build.sh`/`build_test.sh` de paquetes y `platform/android/build_apk.sh`) y con `ast.parse` los 11 ficheros Python listados, fallando si
  falta o es inválido alguno, y añade el paso condicional
  `Build Blood desktop_ui frontend and headless smoke` que compila `dust_desktop_ui.main` en
  release, ejecuta `homebrew_ds_3d.nds --headless-frames 30` y comprueba
  `fb_hash=0xbc52c854787b4034`, más smokes headless multi-consola `--console 3ds`
  (`homebrew_3ds.3dsx`, 5f, `fb_hash=0x119d609d8730178c`) y `--console switch`
  (`homebrew_nx.nro`, 5f, `fb_hash=0x52bda05e66a4a325`). Después ejecuta
  `timeout 120 bash tools/smoke_desktop_ui_interactive.sh --skip-build --strict` bajo Xvfb
  (`xdotool` instalado en dependencias). Luego `tools/ci_checks.sh`
  (`Run supplementary desktop package and C checks`), que cubre sintaxis shell/Python, C ABI,
  oráculo congelado, builds/tests C de audio, gamepad (build + self-test) y gpu/gpu_integration,
  presence_ipc, stub JNI, check_static Android (12 grupos) y web (11 grupos), test runtime del
  servidor web, smokes GDB/control, validación estática de empaquetado (9 grupos), `verify_desktop_ui.sh`
  + bench headless y smoke de empaquetado Linux (tarball + binario extraído); tras `ci_checks`, el
  paso `Audit Rust migration (F5 burn-down)` se ejecuta siempre (sin depender de Blood) y falla si
  falta `tools/audit_rust_migration.sh`, ejecuta
  `bash tools/audit_rust_migration.sh --json > target/rust-migration-audit.json`, valida el
  schema `dust-rust-migration-audit`, imprime los totales del resumen y falla si la salida es
  inválida; el artefacto `blood-bench-reports` incluye ese JSON y los informes de bench
  (`if-no-files-found: warn`, aunque falte Blood); luego
  `tools/bench_desktop_ui.sh --headless --frames 30 --skip-build` (tabla
  Markdown de los 5 homebrew + check de hashes, artefacto `target/desktop-ui-bench-report.md`) y un
  smoke con ventana bajo `timeout 60 env DESKTOP_AUDIO_PCM=null xvfb-run -a ./target/dust-desktop-ui
  --rom target/roms/homebrew_ds_3d.nds --bench-frames 5 --no-audio --no-gamepad`
  (`continue-on-error`, requiere Vulkan/lavapipe);
  compila además `dust_wasm` con `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`
  y ejecuta los E2E WASM Node; después, condicional a Blood disponible, instala Chrome con
  `browser-actions/setup-chrome@v1` (`install-dependencies: true`) y ejecuta
  `DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
  target/roms/homebrew_ds.nds` en `experiments/blood-dust` con `DUST_BROWSER_BIN` del output
  `chrome-path` (YAML/run blocks validados localmente, Actions no ejecutadas localmente). Sin pasos de Switchblade. Los pasos Rust de toolchain/bench/paridad son
  opt-in vía `workflow_dispatch` con `rust_parity=true` (default Blood-only).
- **Benchmark desktop_ui (`tools/bench_desktop_ui.sh`):** arnés sobre `DESKTOP_UI_BENCH` con
  `--headless`, `--rom <path>`, `--frames N`, `--runs R`, `--skip-build`, `--output markdown|json`;
  resuelve el compilador igual que `verify_desktop_ui.sh` y autodetecta el wrapper/sysroot local. Salida Markdown
  con `emu`/`present`/`wall` ms/f, p50/p99 y `fb_hash`, con check de hashes homebrew a 30 frames.
- **Pendiente F0a/F0b/F1:** verificación de pacing p99 sostenido a 59.8261 Hz y de 0
  asignaciones/recreaciones por frame (el host oficial Linux aún no expone `CAP_EXTERNAL_TEX`;
  optimizar cuando upstream lo soporte); soak de audio <30 ms y 0 underruns durante 15–30 min
  (soak de 60 s con PCM nulo PASS en DS/3DS/Switch; falta long-run/hardware real);
  comparación input-to-photon frente al fallback SDL2 (gate real bloqueado por el host `ui` fijado
  0.0.26: timestamps en dispatch/poll y no en llegada OS, sin present fence Linux y sin `EV_KEY_UP`
  en X11/Wayland; el fallback SDL2 tampoco da timestamps/soak; ya hay proxy poll→present-return
  implementado con campos `input_to_present_*` y `--max-input-p99-ms`, distinto del gate real); runtime real macOS/Windows sin verificar (stubs null
  portables añadidos para audio/gamepad/presence; faltan backends nativos y compilación/runtime
  reales en esos OS);
  cablear `desktop_cli` y `desktop_control` en `desktop_ui` (`desktop_dialogs` y presencia
  opcional ya cableados); completar paridad interactiva para 3DS/Switch (Hub/recents/Settings/
  Saves gestionados/Log/Firmware, quick save/load F5/F9, logging de consola, audio y bindings de
  teclado desde config cargada ya cableados; Debug sigue solo DS y Launch gated con
  `launch_supported=false`/no-op en consolas); loader
  de firmware en el core; hotkeys fast-forward/reset/escala/fullscreen/vsync siguen no-op;
  APK Android real/on-device sin verificar (driver `build_apk.sh` existe; `--check` con fixtures
  sintéticos `READY`/negativos y `verify_android.sh` PASS).

## Referencia arquitectónica Switchblade (sin código copiado)

Switchblade se consulta solo como referencia externa. Las ideas que se adoptan se reimplementan en
Blood/C propios con tests propios; no se sincroniza ni vendoriza ningún árbol de Switchblade.

| Idea de Switchblade | Implementación en Dust |
|---|---|
| App lógica/UI/estado/render encoding/tests en Blood-first | `desktop_ui/src/{logic,main,tests}.blood`: vista `DsView` (`ui.App`) sobre el paquete oficial Blood `ui`, layout/eventos/input y loop en Blood |
| Host nativo delgado C/ObjC/Win32 para ventana/GPU/texto/OS | Host Linux oficial del paquete Blood `ui` (wgpu-native/Wayland/XCB/FreeType/HarfBuzz); futuros hosts macOS/Windows delgados sin lógica de dominio |
| Servicios componibles y tests headless | `ui.Window.headless` + `w.step_host`, `desktop_hub`/`desktop_debug` headless, `desktop_audio`, `desktop_gamepad`, `desktop_control` (`Session`/`DustSession`); servicios propios en `packages/desktop_*` |
| Packaging | `platform/linux` + `tools/package_desktop_ui.sh` + `.desktop`; templates macOS/Windows (`package.sh`/`package.ps1`) sin ejecutar fuera de Linux |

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
| `desktop_ui` | App Blood-first (`DsView` sobre `ui.App`) + host Linux oficial del `ui` v0.0.26; hilo emu/triple buffer (`desktop_core`), config runtime, log con sink y overlay Log cableado al buffer, input remapeable/hotkeys, diálogos de ROM y carpeta (`desktop_dialogs`), presencia Discord opcional (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`), Start Hub/Settings/Saves/Debug/Firmware/Log (`desktop_hub`), recents, firmware discovery, saves/slots 1..9 con previews v2, batería (detección/sidecar/autosave), capturas F12 PNG, `--diagnostics` JSON redactado y modos `--console auto|ds|3ds|switch` (3DS/Switch software interactivo/headless/bench + capturas/diagnostics, Hub/recents/Settings/Saves gestionados/Log/Firmware + quick save/load F5/F9 genérico vía `CoreSession`+`desktop_saves` con guard `rom_hash`, logging `LogBuffer`/`--log`, audio `desktop_audio` al sample rate del core con ajuste DS-only, pausado mientras el Hub está abierto, y bindings de teclado desde config cargada; Settings persiste config y reabre audio al sample rate de consola; la entrada de texto del Log no colisiona con hotkeys; la sesión siembra el ROM activo en recents para inferir consola en slots; Debug solo DS y Launch gated con `launch_supported=false`/no-op registrado en consolas). 123 tests en `src/tests.blood`. Futuro: cablear CLI/control, hotkeys completas y hosts macOS/Windows |
| `desktop_core` | Worker de emulación + triple buffer en Blood, input compartido y upload raw `blood_ui_image`; 11 tests (estrés/concurrencia con hilo real; flake resuelto: timing del test 1.5 s→guard 10 s, sin carrera; 20 iteraciones limpias) |
| `desktop_config` | Config global/por juego, overrides, clamping, remap, JSON versionado, rutas XDG, recuperación con backup y store de overrides por juego (claves, save/load/delete/list, precedencia); 32 tests |
| `desktop_saves` | Slots quick/1..9, envelope `DSLS` v1/v2, DSSV v8, batería y previews PNG v2 comprimidas; 37 tests |
| `desktop_hub` | Start Hub (recents+búsqueda+scan + metadata/digest/consola por consola), Settings, Saves (metadata/previews, resolución de consola de slots y labels de preview), Debug, Firmware (disco), overlay Log con `ui` oficial, a11y y snapshots; `save_generic_slot_with_preview`; 105 tests headless (layout de acciones en grid 2/3 columnas a 256x384/400x480 y fila a 1280x720); wiring DS y 3DS/Switch (Debug oculto/ignorado y Launch deshabilitado/gateado: botón deshabilitado, `Activate`/`LaunchRom` ignorados en consolas vía `debug_supported`/`launch_supported`; slots infieren consola desde recents sembrados) |
| `desktop_debug` | Hexdump, snapshots CPU/ROM/VRAM/audio, disasm ARM+Thumb, view models y APIs de edición de memoria/registros; 36 tests |
| `desktop_gdb` | Servidor GDB RSP TCP/stdio, target.xml/vCont/no-ack, handshake GDB 15; 24 tests + smoke |
| `desktop_control` / `desktop_control_client` / `desktop_control_client_ipc` / `desktop_control_cli` | Daemon JSON-RPC 2.0 por stdio/UDS/MCP/HTTP/SSE con screenshot PPM/PNG y edición/debug (`memory_write`, registros, `cpu_state`, `disasm`); 51 tests + smoke real (431 a cabecera >64 KiB, 413 de body completo 16 MiB+1 con daemon sano; `LineFramer` 16 MiB con parse `-32700` y cierre limpio de stdio/UDS en exceso, daemon UDS sigue sirviendo; UDS tras `-32700` con `dust_uds_finish` (`shutdown(SHUT_WR)` + drenado acotado newline/EOF/16 MiB/250 ms monotónica antes de `uds_close`), smoke 20 overflow + estancada con timeout, 10/10 sin resets; shortcut: escribir más allá del tope/timeout puede resetear); cliente puro JSON-RPC/MCP/HTTP/SSE con 22 tests; transporte C11 UDS/TCP + adaptadores con 11 tests + smoke C; CLI one-shot socket/HTTP con 9 tests y E2E real UDS/HTTP contra el daemon vía `tests/smoke.py` en `ci_checks.sh` |
| `desktop_audio` | ALSA S16 estéreo configurable al sample rate pedido (32768 DS, 32728 3DS, 48000 Switch en `desktop_ui`; ajuste DC/gain solo DS), capacidad de ring sample_rate/8 acotada a [1024, 32768] frames (32768→4096, 32728→4091, 48000→6000; `RING_CAPACITY_FRAMES=4096` es del modelo Blood, no del backend ALSA) + DRC, volumen/mute, stats, pause, fast-forward y helpers sync-to-audio; 10 tests + humo C. macOS/Windows enlazan `c/desktop_audio_null.c` (open error, UI muteada): compilan/chequean sin sonido. Futuro: mic, backends nativos CoreAudio/WASAPI |
| `desktop_gamepad` / `desktop_input` | `evdev`/hotplug + 6 tests; modelo puro de bindings/remap/chords/gamepad/router con 14 tests. macOS/Windows enlazan `c/gamepad_null.c` (open 0, sin dispositivos). Futuro: backends nativos `GCController`/XInput/WGI |
| `desktop_recents` / `desktop_firmware` / `desktop_log` / `desktop_diagnostics` / `desktop_png` | Recents+scan XDG (31 tests); firmware discovery/validación (10 tests; loader del core pendiente); log buffer+sink+modelo `LogViewer` (23 tests); informe diagnóstico con redacción/JSON atómico (20 tests, usado por `desktop_ui --diagnostics`); PNG encoder/decoder con deflate comprimido fixed-Huffman (18 tests) |
| `desktop_dialogs` / `desktop_cli` / `desktop_console` / `desktop_console_ui` | Diálogos nativos + runner argv con timeout/ejecución Linux real (24 tests, cableado en `desktop_ui` para diálogo de ROM y selección de carpeta; `host_env` fallback a `std.os.target` sin `OS`/`OSTYPE`); modelo CLI/env puro con `--diagnostics`/`DUST_DIAGNOSTICS` y paridad con `desktop_ui` (37 tests, sin cablear); sesión multi-consola software (13 tests; `audio_sample_rate`/`rom_hash` por sesión) + adaptador `ui` (7 tests, usado por `desktop_ui` en 3DS/Switch) |
| `desktop_presence` / `desktop_presence_ipc` | Protocolo Discord IPC puro (15 tests) + shim C11 UDS/Connection/PresenceService/PresenceRunner con retry/backoff/ping (18 tests + smoke C); `discord_ipc.c` en Linux/macOS, `discord_ipc_null.c` en Windows; cableado opcional en `desktop_ui` con tests de transporte falso, sin probar con Discord real |
| `desktop_gpu` / `desktop_gpu_integration` | Prototipos C11 `wgpu-native` v29 headless 2D/3D + pixel-diff CPU (**310 checks PASS de núcleo GPU**), host shim expuesto a FFI/wrappers Blood (guard de slice fuente, 1 test VM) y 49 checks host shim (30 positivos + 19 rechazos) en integración; standalone no enlazado en `desktop_ui`; gate real C ABI+present 5/5 ROMs, 160 casos pixel-exactos + 5 hashes 1x. Bloqueado upstream para runtime (`ui` Linux sin `CAP_EXTERNAL_TEX`/texturas externas y `desktop_gpu` sin API same-device; ver F3). Futuro: integrar, render-to-texture compartido y backends GPU |
| `desktop_web` + `android_jni` | Contrato puro shell/input/savestate (19 tests) + shell JS/WASM con PWA/offline v6, botones Install/Update y controles táctiles; shim JNI C11 + Kotlin `NativeCore.kt` con stub tests host; skeleton `platform/android` (classic Views, AudioTrack, recursos/iconos, persistencia, capturas) + driver `build_apk.sh` (`--check` validación offline de prerequisitos/versiones: hosts Linux x86_64/macOS, Windows rechazado, tokens release exactos, fallback JDK macOS, Gradle probado con JDK seleccionado; fixtures `READY`/negativos); APK real sin construir/verificar |
| `packages/desktop` | Fallback SDL2 y benchmark hasta F5 |

## Matriz de paridad con `frontend/desktop`

Leyenda fase: F0a ventana/textura/teclado/audio básico; F0b base producto; F1 paridad DS + hosts; F2
automatización headless; F3 GPU acelerada; F4 Android/WASM; F5 retirada Rust.

| Área | Estado en Rust (`frontend/desktop/`) | Responsabilidad Blood (propia + `ui` oficial) | Fase |
|---|---|---|---|
| Ventana/UI | `winit 0.30`, `wgpu 23`, `imgui 0.12` forks, docking/tables (`src/ui/window.rs`, `Cargo.toml`); menús Emulation/Config/Debug, título/FPS, ventana pantalla | `desktop_ui` (`DsView` sobre `ui` oficial, host Linux; capturas F12) + `desktop_hub` (Start Hub/Settings/Saves/Debug/Firmware/Log + a11y) + `desktop_console_ui` (adaptador software 3DS/Switch); diálogos nativos cableados; faltan hosts macOS/Windows (stubs null portables permiten compilar/chequear, sin runtime real verificado) | F0a/F0b/F1 |
| Bucle/pacing | `src/emu.rs`: hilo emu, triple buffer, pausa/reset/stop, frame limit, fast-forward X2/X4/Max, paused limit, sync-to-audio, pasos de agente | `desktop_core` (worker+triple buffer) + `desktop_ui` interactivo (pausa con Hub abierto) y soak interactivo con auto-exit (`--soak-seconds S`, `DESKTOP_UI_SOAK`); `desktop_audio` helpers sync/DRC; bench/headless monohilo; faltan fast-forward/restart/sync-to-audio en la app y soak sostenido/hardware | F0a/F1 |
| Render DS soft | `dust-soft-2d` sync/lockstep, `dust-soft-3d`; `FrameData`/`emu_api::FrameBuffer`; rotación, integer scale, full-window | `desktop_ui` + `sh.replace_image` (framebuffer RGBA, `fb_hash`/paridad píxel); gates de 0 recreaciones y p99 pendientes | F0a |
| Render DS GPU | `dust-wgpu-2d`/`dust-wgpu-3d` threaded, `resolution_scale_shift`; `blood_gpu.rs` stream DGPU; features `3ds`/`switch` | `desktop_gpu` (prototipos C11 `wgpu-native` 2D/3D + pixel-diff CPU, 310 checks PASS de núcleo GPU, host shim FFI/wrappers Blood con guard de slice fuente y 1 test VM) + `desktop_gpu_integration` (5/5 ROMs, 160 casos present pixel-exactos, 5 hashes 1x, 49 checks host shim: 30 positivos + 19 rechazos); falta integrar en runtime `ui` oficial, render-to-texture y SSIM PICA200/Maxwell | F3 |
| Consolas | DS por defecto; `3ds`/`switch` opcionales vía `emu-api`; Start Hub detecta extensión/metadata | `desktop_console` + `desktop_console_ui` (DS/3DS/Switch software); `desktop_ui --console auto|ds|3ds|switch` con autodetección, 3DS/Switch interactivo/headless/bench con Hub/recents/Settings/Saves gestionados/Log/Firmware, quick save/load F5/F9 genérico, logging de consola (`LogBuffer`/`--log`/diagnostics), audio interactivo (`desktop_audio` al sample rate del core, ajuste DS solo DS, volumen/mute/`audio.enabled`/`--no-audio`, pausado con Hub abierto), bindings de teclado desde config cargada, texto del Log sin colisión con hotkeys y ROM activo sembrado en recents para inferir consola en slots; DS con app completa; Debug sigue solo DS y Launch/cambio de ROM gateado con `launch_supported=false`/no-op registrado en consolas; `desktop_recents` detecta consola/metadata | F1 (velocidad F3) |
| Teclado/táctil | `src/input.rs`, `input/map.rs`, `Trigger` global/juego, touch bounds rotados (`ui.rs`) | `desktop_ui` (`sh.poll_window`/`HostEvents`, touch inferior) + `desktop_input` (bindings/remap/chords/router) | F0a/F0b |
| Gamepad | **Ausente** en Rust desktop (solo teclado/ratón/táctil) | `desktop_gamepad` (`evdev`/hotplug en Linux; null stub en macOS/Windows) + `desktop_input` (mapping/deadzone/router); sin hardware físico probado | F0a/F0b/F1 |
| Audio salida/entrada | `cpal 0.15`, ring buffer `src/audio/output.rs`, chunk, volumen, interpolación nearest/cubic, `xq-audio`, sync/mute, mic `src/audio/input.rs` | `desktop_audio` (ALSA ring+DRC en Linux; null stub en macOS/Windows sin sonido, volumen/mute/stats/pause/ff, sync helpers); volumen/mute/`audio.enabled` cableados en `desktop_ui` para DS y 3DS/Switch (`desktop_audio` abierto al sample rate del core 32768/32728/48000; ajuste DC/gain solo DS; samples encolados tras step; stats solo con diagnostics/soak y cierre limpio); faltan mic, backends nativos macOS/Windows y soak 15–30 min/hardware real (60 s PCM nulo PASS en DS/3DS/Switch) | F0a salida; F0b controles/mic |
| Config | `src/config.rs` + `config/setting.rs`: global/juego, overrides/origen, secciones Paths/UI/Audio/Saves/Emulation/Input/Debug/Discord/Agent, recientes | `desktop_config` (secciones, overrides, clamping, remap, JSON versionado, XDG, recuperación y store de overrides por juego) cableado en `desktop_ui`/`desktop_hub` para config runtime y Settings UI/hub (DS/3DS/Switch; Settings persiste config y reabre audio al sample rate de consola); la config cargada se usa en DS/3DS/Switch para startup/logging/diagnostics y bindings de teclado. El store/resolve de overrides por juego existe y está testeado en `desktop_config` pero `desktop_ui`/`desktop_hub` aún no lo llaman y no hay UI; 32 tests | F0b/F1 |
| Saves/slots | `config/saves.rs` single/multi-slot, layout/rename/remove, `save_interval_ms`, RTC offset, include save en savestate | `desktop_saves` + `desktop_ui`/`desktop_hub`: quick + slots 1..9 en DS, quick F5/F9 y slots gestionados del Hub genéricos en DS/3DS/Switch vía `CoreSession`+`desktop_saves` (con guard `rom_hash`), `DSLS` v1/v2, previews PNG v2 comprimidas, DSSV v8, batería/sidecar/autosave; 37 tests | F0b/F1 |
| Savestates | F2/F4 quick save/load, slots con nombre, preview, incluir save, estados de agente (`ui/savestate_editor.rs`); core `DSSV v8` | `desktop_saves`/`desktop_ui` (quick/1..9 en DS + quick F5/F9 genérico DS/3DS/Switch, previews v2, batería) + `DsCore.save_state/load_state`; falta editor de estados/agente | F0b/F1 |
| Start Hub | Recientes, iconos/títulos parseados, preview/último savestate, navegación teclado, drag-drop, firmware, settings (`ui/start_hub.rs`) | `desktop_hub` + `desktop_recents` + `desktop_firmware` + `desktop_ui`: recents con búsqueda/borrado/play count, scan biblioteca, Settings, Saves, Debug (DS-only), Firmware, overlay Log y a11y en DS y 3DS/Switch (Debug oculto y Launch gated con `launch_supported=false`/no-op en consolas); faltan iconos/drag-drop y loader de firmware en core | F0b/F1 |
| Vistas debug | Feature `debug-views`: ARM7/9 estado/memoria/disasm, paletas, BG maps, canales audio, DS ROM info, FS (11 vistas); `debug_views/` | `desktop_debug` (36 tests: ARM+Thumb disasm, CPU/ROM/VRAM/audio, hexdump virtual, APIs de edición memoria/registros) + `desktop_hub`/`desktop_ui` headless y panel Log en hub cableado al buffer; faltan paletas/BG maps/FS | F1 |
| GDB | Feature `gdb-server`: protocolo remoto, break/watchpoints, step (`emu/gdb_server.rs`) | `desktop_gdb` (RSP TCP/stdio, GDB 15 handshake, target.xml, `vCont`, step, breakpoints software; 24 tests + smoke); faltan watchpoints, ARM7 y modo Thumb de control | F1/F2 |
| Agent | Feature `agent-server`: gRPC tonic, `gui`, control shared/agent/human, help dialog, screenshots, Get/SetConfig (`emu/agent_host.rs`) | `desktop_control` (JSON-RPC stdio/UDS/MCP/HTTP/SSE, screenshot PPM/PNG, edición memoria/registros/cpu_state/disasm; 51 tests + smoke real) + `desktop_control_client` (22 tests) + `desktop_control_client_ipc` (UDS/TCP, 11 tests + C smoke) + `desktop_control_cli` (9 tests, E2E real UDS/HTTP vía `tests/smoke.py` en `ci_checks.sh`); falta adaptador gRPC/help UI y cableado en app | F2 |
| Logging | Feature `logging`: slog term/imgui, consola buffer (`ui/log.rs`) | `desktop_log` (ring/filtros/sink rotado + modelo `LogViewer`; 23 tests) cableado en `desktop_ui`: overlay Log de `desktop_hub` (105 tests) sincronizado al `LogBuffer` (`sync_hub_log`) en DS y en sesiones 3DS/Switch (que también usan `LogBuffer` de consola interactiva con líneas config/rom/window/`ui: exit` y flush a `--log`); `desktop_diagnostics` (20 tests) + `desktop_ui --diagnostics` generan informe redactado compartiendo el buffer | F1 |
| Discord | Feature `discord-presence`: “Playing title”, timestamps, toggle (`ui.rs`) | `desktop_presence` (15 tests) + `desktop_presence_ipc` (shim UDS/Connection/PresenceService/PresenceRunner con retry/backoff/ping; 18 tests + smoke C; UDS Linux/macOS, null shim Windows); cableado opcional en `desktop_ui` (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`, tests con transporte falso); sin probar con Discord real | F1/F2 |
| Updater | **No existe** en Rust desktop; Switchblade sí tiene updater (referencia, no se copia) | No reutilizar; servicio Blood separado solo si producto lo pide | fuera F0–F1 |
| Empaquetado | `platform/{linux,darwin,windows}` (`dust.desktop`, iconos, plist, iss) | `platform/linux` + `tools/package_desktop_ui.sh` (tarball ~1.6 MB: build completo validado con contenido, smokes extraídos 7/7 DS/3DS/Switch, `--diagnostics`, `desktop-file-validate`, `install.sh --destdir`, `ldd` limpio; `tools/verify_packaging_repro.sh` PASS local con umask 002/022, dos builds con SHA-256 y bytes idénticos (el hash varía con el binario/epoch, instantánea de validación, no contrato fijo) y permisos normalizados; `libwgpu_native.so` externo no bundleado y riesgo `RUNPATH` documentado; smoke de tarball+binario en `ci_checks.sh`); `platform/macos/package.sh` + `Info.plist`/`PACKAGE-README.md`/`THIRD-PARTY-NOTICES.md` y `platform/windows/package.ps1` + `installer.nsi`/`PACKAGE-README.md`/`THIRD-PARTY-NOTICES.md` como scripts/templates no ejecutados fuera de Linux (hosts Metal/D3D12 sin wgpu-native; stubs null portables de audio/gamepad/presence permiten compilar/chequear, pero no hay sonido/gamepad hasta backends nativos); `platform/android` skeleton (12 grupos estáticos) | F1/F4 |
| Bench/headless | `--bench-frames`, `DESKTOP_BENCH`; `bench_desktop.sh`; SDL2 baseline Blood | `desktop_ui --bench-frames/--headless-frames` (`DESKTOP_UI_BENCH backend=blood_ui|blood_ui_headless`, headless oficial `ui.Window.headless` + `w.step_host` en tests); `verify_oracle.sh` contra `golden_oracle.json` sin Rust; mantener fallback SDL2 en `bench_desktop.sh` | F0a/F2/F5 |

## Fases y gates

- **F0.0 — Spike (completado).** Pila desktop compilada con Blood **0.0.26**: `desktop_ui` sobre el
  `ui` oficial y su host Linux, `desktop_audio`, `desktop_gamepad`; ventana con viewport DS, tests
  headless y paridad `fb_hash` en 5 ROMs homebrew (`tools/verify_desktop_ui.sh`, hoy 7/7 con
  3DS/Switch; `--skip-consoles` deja 5/5 DS). **Gate**
  cumplido.
- **F0a — Shell Linux (mayormente completo; gates pendientes).** Hecho: `desktop_ui` con `ui`
  oficial (imagen RGBA `replace_image`, input `HostEvents`, `Esc`), worker/triple buffer
  (`desktop_core`, 11 tests; flake de estrés resuelto: timing del test, guard de 10 s), audio ALSA (`desktop_audio`),
  gamepad `evdev` (`desktop_gamepad`), paridad
  `fb_hash`, headless oficial, `DESKTOP_UI_BENCH` con p50/p99 y cadencia (29/30, 96.67% en 30f),
  `tools/soak_desktop_ui.sh` para RSS/pacing (modo bench sin pacing) y soak interactivo con
  `--soak-seconds S` (entero positivo <=86400; `desktop_ui` mide periodos reales, pacing por deadline absoluto y auto-exit;
  el arnés hace `unset DUST_DISCORD_CLIENT_ID`, pasa `--no-presence`, aísla `HOME`/`XDG_CONFIG_HOME`/cwd
  por corrida —sin limpiar `XDG_DATA_HOME`/`XDG_STATE_HOME`— (el sidecar de batería `<rom>.sav`
  junto al ROM no se aísla ni copia, por lo que un ROM con batería puede leer/escribirlo entre
  corridas), valida `SOAK_DESKTOP_UI_TIMEOUT`
  positivo y umbrales no negativos no vacíos, parsea `DESKTOP_UI_SOAK` —frames/duración razonable/
  `target_interval_ns`>0/wall p50-p99/FPS p50-p99-media/cadencia/present/
  `input_to_present_samples/p50_ns/p99_ns` todos o ninguno numéricos/`audio_stats` campo a campo
  (campos desconocidos/malformados fallan con detalle; vacío solo válido sin gates de audio)— y
  aplica gates de audio `--require-audio`/`--max-audio-underruns N`/`--max-audio-latency-ms MS`
  (entero, usa `latency_ms`; exigen `--soak-seconds`, rechazan `--no-audio` y fallan si
  `audio_stats` está vacío; `--require-audio` no exige `frames>0` porque la cola es instantánea;
  bench/headless rechaza gates de audio; sin `--min-audio-frames`) y
  `--max-p99-ms` (wall p99, aplicable en bench y soak)/`--max-input-p99-ms` (exige `--soak-seconds`,
  rechazado en bench/headless; falla si falta el p99 de input o lo excede)/`--min-cadence-pct`,
  timeout por defecto S+60 s; la tabla añade `input->present n` y `p50/p99 ms`; aunque
  `--soak-seconds` admite hasta 86400 s, `SOAK_SAMPLE_CAP=262144` es un prefijo
  (~72.8 min a 60 Hz, ~18.2 min a 240 Hz): pasado el tope siguen
  contando la corrida completa `frames`, totales wall, `wall_ms_per_frame`, `fps_mean`,
  `on_target_frames`, `dropped_frames` y `cadence_pct`, mientras que percentiles
  (wall/present/input-to-present p50/p99 y `fps_p50`/`fps_p99` derivados) y el vector/contador
  `input_to_present_samples` (columna `input->present n`) solo cubren el prefijo
  —usar <= ~1 h a 60 Hz para p99 válido—);
  verificación corta directa de 5 s bajo Xvfb **PASS** (~5001 ms,
  cadencia ~86 % en Xvfb; hashes release 7/7 sin cambios, 3D `bc52c854...`), soak real de 1 s
  PCM nulo (`DESKTOP_AUDIO_PCM=null`) **PASS** con `--require-audio --max-audio-underruns 0
  --max-audio-latency-ms 50` (`frames=0/4096` en DS/32768 Hz, `0/4091` en 3DS/32728 Hz,
  `0/6000` en Switch/48000 Hz; 0 underruns, latencia <=50 ms) y
  `tools/smoke_desktop_ui_interactive.sh` **PASS** con
  el binario release actual en local con Xvfb+xdotool para DS/3DS/Switch (`--console
  ds|3ds|switch`/`SMOKE_DESKTOP_UI_CONSOLE`, por defecto `ds`; ventana, F5/F9/F12/F2/Esc, PNG
  256x384 393698 bytes en DS, salida limpia, log y diagnostics JSON; en no-DS aserciones de log
  limitadas a eventos comunes; con presencia desactivada `strace` sin llamadas `socket`/`connect`
  a Discord), ejecutado también en CI con `--skip-build --strict` (DS por defecto). **Gates pendientes:**
  p99 sostenido a **59.8261 Hz** (el soak interactivo ya existe, con verificación corta de 5 s en
  Xvfb; siguen pendientes la ejecución sostenida 15–30 min y la medida p99 en hardware real; no hay
  resultado long-run aún y no se declara pasado el gate de 59.8261 Hz);
  **0 asignaciones/recreaciones por frame** (el host Linux 0.0.26
  aún no anuncia `CAP_EXTERNAL_TEX` ni implementa texturas externas; `replace_image` recrea textura);
  latencia de audio **<30 ms** y **0 underruns en soak de 15–30 min** (y probar hardware real);
  latencia **input-to-photon** frente al fallback SDL2: el gate real está bloqueado por el host
  `ui` oficial fijado 0.0.26 —`HostEvent.t_ns` se estampa en dispatch/poll y no en llegada OS
  (descarta timestamps X11/Wayland), sin present-complete/fence en Linux (`blood_ui_gpu_fence` es
  stub; `wgpuDevicePoll` mide encolado, no fotón) y sin emisión `EV_KEY_UP` en Linux X11/Wayland—;
  el fallback SDL2 tampoco aporta timestamps ni salida de soak. Ya existe la instrumentación
  **proxy** poll→present-return implementada (delta desde el `t_ns` del input hasta el reloj del
  host tras presentar; `DESKTOP_UI_SOAK` y diagnostics exponen `input_to_present_*` y el arnés
  `--max-input-p99-ms`, verificado por tests y soak corto bajo Xvfb/xdotool; distinta del gate
  real, no mide hardware ni fotón); el gate real requiere timestamps/fence del host upstream o
  fotodiodo de hardware.
- **F0b — Base de producto Linux (ampliamente completa).** Paquetes cableados y testeados:
  `desktop_config` (32 tests: store de overrides por juego incluido), `desktop_saves` (37 tests:
  slots 1..9, DSSV v8, batería, previews v2 PNG comprimidas), `desktop_hub` (105 tests: Start
  Hub/Settings/Saves/Debug/Firmware/Log + a11y/previews, metadata/digest/consola de recents,
  resolución de consola de slots y labels de preview, `save_generic_slot_with_preview`,
  `debug_supported`/`launch_supported` para consolas, layout de acciones en grid 2/3 columnas a
  256x384/400x480 y fila a 1280x720),
  `desktop_debug` (36 tests: edición
  memoria/registros + Thumb), `desktop_recents` (31), `desktop_firmware` (10), `desktop_log` (23:
  buffer/sink/LogViewer), `desktop_diagnostics` (20: informe redactado), `desktop_input` (14); app
  `desktop_ui` con config/log/input/recents/hub/saves/previews/batería/screenshots F12/diagnósticos,
  overlay Log del hub cableado al buffer de la app y 123 tests en `src/tests.blood` (conteo actual;
  puede crecer con trabajo en curso). `desktop_dialogs` está cableado en la app (24 tests, runner
  argv incluido: diálogo de ROM y selección de carpeta); presencia Discord opcional cableada
  (`desktop_presence_ipc`, 18 tests, transporte falso; sin probar con Discord real);
  `desktop_console_ui` ya se usa para 3DS/Switch (`--console`, capturas/diagnostics, Hub/recents/
  Settings/Saves gestionados/Log/Firmware, logging de consola `LogBuffer`/`--log`, audio
  interactivo al sample rate del core con ajuste DS-only, quick save/load F5/F9 genérico para
  DS/3DS/Switch y bindings de teclado desde config cargada; Settings persiste config y reabre
  audio al sample rate de consola; audio pausado con Hub abierto, texto del Log sin colisión con
  hotkeys y ROM activo sembrado en recents para inferir consola en slots; Debug sigue solo DS y
  Launch gated con `launch_supported=false`/no-op en consolas); falta
  cablear `desktop_cli` (37 tests, con
  `--diagnostics`/`DUST_DIAGNOSTICS` y paridad con `desktop_ui`), `desktop_control` (51 tests) y
  `desktop_control_cli` (9 tests);
  hotkeys fast-forward/reset/escala/fullscreen/vsync no-op; loader de firmware en core; gates F0a
  sin regresión.
- **F1 — Paridad funcional DS + hosts (cobertura amplia, no cerrada).** Listos por paquete: debug
  ARM+Thumb+edición (36), GDB RSP TCP/stdio compatible GDB 15 (24 + smoke), UI multi-consola
  software (`desktop_console` 13 + `desktop_console_ui` 7; 3DS/Switch en `desktop_ui` con
  interactivo/headless/bench + capturas/diagnostics, logging y audio de consola), empaquetado Linux (`tools/package_desktop_ui.sh` +
  `platform/linux`, build completo validado: tarball ~1.6 MB, smokes extraídos 7/7 DS/3DS/Switch,
  `--diagnostics`, `desktop-file-validate`, `install.sh --destdir`, `ldd` sin `not found`;
  `tools/verify_packaging_repro.sh` PASS local (umask 002/022, dos builds con SHA-256 y bytes idénticos;
  el hash varía con el binario/epoch y es una instantánea de validación, no contrato fijo; permisos
  normalizados); `libwgpu_native.so` externo no bundleado y riesgo `RUNPATH` documentado),
  saves/config/firmware/recents/presence (15 + 18 tests, presencia opcional
  cableada con transporte falso, sin Discord real), diálogos (24 tests), CLI puro (37 tests, con
  `--diagnostics`/`DUST_DIAGNOSTICS`),
  diagnósticos (20 tests + `--diagnostics` en app). Portabilidad macOS/Windows: backends null
  portables de `desktop_audio`/`desktop_gamepad`/`desktop_presence_ipc` (Linux/macOS UDS en
  presence) y fallback `std.os.target` en `desktop_dialogs` permiten compilar/chequear, pero sin
  sonido/gamepad en esos OS hasta backends nativos; compilación/runtime real macOS/Windows sin
  verificar. **Pendiente:** soak 1h RAM plana/0 underruns,
  paridad completa de vistas debug (paletas/BG
  maps/FS) y hosts macOS/Windows runtime (scripts/templates estáticos + stubs null; sin verificar
  compilación/runtime reales), 3DS/Switch con Hub/recents/Settings/Saves gestionados/Log/Firmware,
  quick save/load F5/F9, logging y audio ya cableados; faltan Debug (solo DS) y Launch/cambio de
  ROM gateado con `launch_supported=false` (no-op registrado en consolas), firmware cargado
  en core.
- **F2 — Control/automatización headless (ampliamente cubierto).** `desktop_control`: JSON-RPC 2.0
  stdio + UDS + **MCP** (`--mcp`, tools de sesión y debug) + HTTP/1.1 loopback (`/rpc`, `/health`,
  `/events` SSE), screenshots PPM/PNG, métodos de sesión y edición/debug (`memory_write`,
  `register_read`/`register_write`, `cpu_state`, `disasm` ARM/Thumb/auto), 51 tests + smoke Python
  real de los 4 transportes (endurecimiento `LineFramer` 16 MiB/scratch 4096 B con parse `-32700` y cierre limpio en exceso (UDS: `dust_uds_finish` hace `shutdown(SHUT_WR)` + drenado acotado newline/EOF/16 MiB/250 ms monotónica antes de `uds_close`, daemon sigue sirviendo, smoke 20 overflow + estancada con timeout 10/10 sin resets; shortcut: seguir escribiendo tras el tope/timeout puede resetear), cabecera >64 KiB 431, body completo 16 MiB+1 413 con daemon sano); `desktop_control_client` puro (22 tests); `desktop_control_client_ipc`
  con shim C11 UDS/TCP y adaptadores (11 tests + C smoke con servidores falsos); `desktop_control_cli`
  cliente socket/HTTP con 9 tests y E2E real contra el daemon (UDS/HTTP) vía
  `packages/desktop_control_cli/tests/smoke.py`, ejecutado por `tools/ci_checks.sh`. **Pendiente:**
  adaptador gRPC fino para clientes congelados/help UI y cableado en app.
- **F3 — Render GPU acelerada en Blood (`wgpu-native`).** Prototipos C11 standalone `desktop_gpu`
  con pixel-diff frente a referencia CPU (2D fullscreen/tiles/tilemap/affine/OBJ/composite; 3D
  solid/textured/paletted/fog/edge/scene multi-capa; **310 checks PASS de núcleo GPU**; host shim
  expuesto a declaraciones/wrappers FFI Blood con guard de slice fuente y 1 test VM) y
  `desktop_gpu_integration` (C ABI como oráculo + present path: 5/5 ROMs homebrew, 160 casos
  pixel-exactos, 5 checks de preservación de hash a 1x, 49 checks del host shim: 30 positivos + 19
  rechazos), no enlazados en el runtime `ui` oficial. **Bloqueo runtime:** `desktop_gpu` renderiza
  offscreen con readback CPU; el host Linux oficial de `ui` 0.0.26 no anuncia `CAP_EXTERNAL_TEX`,
  deja los uploads de texturas externas como stubs y recrea textura en cada upload de imagen raw.
  El present zero-copy/zero-recreate real requiere soporte upstream (`ui` Linux: texturas
  externas/shared-device/textura reutilizada + API same-device en `desktop_gpu`); `desktop_ui`
  sigue con upload software de UI y no hay cableado GPU runtime. Un opt-in interino por roundtrip
  CPU añadiría un segundo dispositivo WGPU/readback y seguiría recreando texturas UI: no adoptado.
  **Gates:** integrar en runtime (bloqueado upstream); render-to-texture sin readback; **pixel-diff**
  DS 2D/3D; **SSIM** PICA200/Maxwell; **≥90% FPS** del oráculo Rust en escenas 3D.
- **F4 — Android/WASM 100% Blood (spikes implementados; Android sin build).** WASM cero imports con
  `dust_wasm_save_state`/`load_state`/`main_ram` y batería DS (`set_backup`/`backup_kind`/
  `battery_size`/`battery_read`/`battery_write`), E2E 5 ROMs (`SAVESTATE_E2E ok=1`, `battery=1`);
  shell JS con gamepad/táctil en pantalla, savestate/drag-drop ROM/.dstate/.sav, controles de
  batería (ABI `set_backup`/import/export/clear), botón Screenshot PNG (`toBlob`/`toDataURL`,
  `preserveDrawingBuffer`), `server.py` local, live region y PWA offline
  (`manifest.webmanifest`/`sw.js`, caché `dust-blood-v6`, botones Install App/Update & Reload)
  (`SHELL_E2E`/`SHELL_STATE_E2E`), más `packages/wasm/web/check_static.py` (11 grupos en CI),
  `tools/verify_web.sh` (build WASM + E2E + check static + dev server + E2E
  navegador real raw-CDP `test_browser.mjs` con Chromium; `SKIP` de navegador
  distinto de `OK`, `--skip-build` respeta `DUST_WASM`/`DUST_ROMS_DIR`, fallo de
  ROMs `RESULT: FAIL`, y `DUST_REQUIRE_BROWSER=1` falla sin navegador; CI lo ejecuta tras los E2E Node WASM
  cuando Blood está disponible con `Setup Chrome for WASM browser CDP E2E`
  (`browser-actions/setup-chrome@v1`, `install-dependencies: true`),
  `Run Blood WASM browser CDP E2E` (`DUST_REQUIRE_BROWSER=1 node
  packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
  target/roms/homebrew_ds.nds` desde `experiments/blood-dust`) y
  `DUST_BROWSER_BIN` del output `chrome-path`; YAML/bloques run validados
  localmente, Actions no ejecutadas localmente; `test_browser.mjs` stubea
  `AudioContext`/`AudioWorkletNode` suspendidos y comprueba resume inicial
  acotado a 250 ms, no rearme en carga repetida, alta/baja real de listeners
  de gesto, reintento tras timeout pendiente de 500 ms, fallback tras rechazo
  y cierre/reset/reintento ante fallo de `addModule`; instalación PWA en
  SO/Firefox/Safari y autoplay real con gesto en Safari/Firefox siguen
  manuales/sin verificar); `desktop_web` puro (19 tests);
  `android_jni` (shim C11 + Kotlin `NativeCore.kt`, stub tests host OK; `tools/verify_android.sh`
  offline con stub JNI + artefactos C ABI + check static + preflight de `build_apk.sh`
  (`SKIP` si faltan SDK/NDK/JDK/Gradle)); `platform/android`
  skeleton clásico con `EmulatorHost`/`AudioTrack` (surface/touch 12-bit/teclado/gamepad, overlay
  de estado, quick save/load, botón `Shot`/capturas PNG, recursos Android clásicos y persistencia
  app-private de savestates/battery; `check_static.py` 12/12 en CI) y `build_apk.sh` (`--check`
  preflight offline solo Linux x86_64/macOS arm64/x86_64 (Windows rechazado limpiamente) con
  tokens release exactos Blood 0.0.26/NDK API 28/`platforms/android-35/android.jar` +
  `build-tools/35.0.0/aapt2`/JDK 17+/Gradle 8.9+ para AGP 8.7.3 (prerelease/sufijos
  rechazados), JDK vía `JAVA_HOME` canonicalizado, `/usr/libexec/java_home -v 17+` en macOS o
  fallback `javac` con marcadores `release`/`bin/java`/`bin/javac` y `/usr` rechazado, Gradle
  probado con el JDK seleccionado, herramientas del `PATH` canonicalizadas absolutas; build
  `dust_cabi` arm64 + `dust_jni.c` NDK clang con
  `-Wl,--no-undefined -Wl,-z,max-page-size=16384` + Gradle `:app:assembleDebug`, `--out-dir`;
  `MISSING_PREREQUISITES` limpio, fixtures sintéticos `READY`/negativos y `--build --out-dir`
  falsos verificados, `tools/verify_android.sh` PASS; `.gitignore` cubre `app/build/`,
  `app/src/main/jniLibs/`, `.gradle/` y `local.properties`).
  **Pendiente:** NDK arm64 real + APK real/on-device sin verificar (faltan NDK/JDK/SDK/Gradle);
  build puede requerir red para deps de Gradle; alineación 16 KB del `.so` core depende del
  linker de Blood; host Android sin UI completa/on-screen/file picker de slots/AAudio;
  `frontend/android` Rust intacto.
- **F5 — Retirada progresiva de Rust (iniciada; default Blood-only, Rust opt-in; oráculo congelado).** Orden: `agent` →
  `desktop` → `emu-api`/DS → renders GPU → 3DS/Switch; binarios/oráculos Rust congelados en CI
  (`frontend/desktop`, `frontend/android/rust`, `rust-bench`) permanecen; baseline Rust congelada
  en `tools/golden_oracle.json` (5 ROMs homebrew, 30 frames, sha256 del binario
  `dust-rust-bench`) y `tools/verify_oracle.sh` verifica paridad Blood sin invocar ni hashear Rust
  (`RUST_SHA` solo se calcula en `--update` manual; el golden no se modifica en verificación normal);
  `tools/verify_all.sh` es Blood-only por defecto (oráculo congelado, sin compilar/invocar Rust ni
  `compare_roms.py`) y la paridad legacy contra Rust es opt-in con `--rust-parity` o
  `DUST_VERIFY_RUST=1`; `bench.sh` exige `--with-rust` o `BENCH_WITH_RUST=1` y sin opt-in sale
  con error remitiendo a `tools/verify_oracle.sh` / `tools/bench_desktop_ui.sh`;
  `bench_desktop.sh` es Blood-only por defecto (`--with-rust`/`BENCH_WITH_RUST=1` para Rust
  precompilado —no lo compila, falla si falta—, `--skip-rust-desktop` alias); `tools/ci_checks.sh` comprueba el oráculo con
  `DUST_RUST_BENCH_BIN=/nonexistent/...`; CI ejecuta `tools/audit_rust_migration.sh --json` tras
  `ci_checks` siempre (sin depender de Blood; falla si falta el script), valida el schema
  `dust-rust-migration-audit` y sube `target/rust-migration-audit.json` como artefacto (falla si la salida es inválida);
  el workflow es Blood-only por defecto y solo `workflow_dispatch` con `rust_parity=true` ejecuta
  toolchain/cache/build Rust y la comparación legacy; mantener SDL2 (`packages/desktop`) como
  fallback hasta superar cada gate. **Auditoría F5:** 144 referencias Rust/oráculo en 8 ficheros
  = 119 paridad legacy opt-in (tras `--rust-parity`/`--with-rust`/`BENCH_WITH_RUST`), 21 oráculo
  golden congelado, 3 guards de migración/test y 1 aviso CI opcional (los 2 comentarios doc-only
  ya fueron reescritos, 146→144 refs/10→8 ficheros, sin cambio de comportamiento). El warning del
  audit es esperado mientras queden paridad Rust opt-in y oráculo congelado, por decisión; no
  implica retirada total de Rust.

## Riesgos y mitigaciones

1. **Compilador Blood pre-alpha (riesgo #1).** Toolchain **0.0.26** fijada en `workspace.blood`
   (`bench.sh`, `bench_desktop.sh` y `tools/verify_all.sh` también la exigen); el pin de los paquetes oficiales
   `ui`/`ui.tokens` (`source: .Blood`, `refs/tags/v0.0.26`, commit
   `5e39bf1df33b6f948a10ad29dc8060682bf0233d`) vive en `package.lock`. CI cachea `0.0.26`, usa
   `BLOOD_TOOLCHAIN=local` y falla si `blood --version` no coincide; medir build >100k LOC, codegen en
   bucles calientes y cross-compile; no actualizar sin PR dedicado.
2. **Switchblade solo inspiración.** Sin código copiado/vendorizado/enlazado: `--inspiration only:
   no Switchblade code copied; monitor upstream ideas manually`. No hay sync automático ni deriva de
   vendor; cualquier idea que se adopte se reimplementa en Blood/C propio con tests propios.
3. **Hilos y frame pacing.** Emulación en hilo separado + triple buffer + DRC; nunca `core.step()`
   dentro de paint; reloj de audio como referencia en reproducción normal; medir p99 a 59.8261 Hz y
   0 allocs/recreaciones por frame. El flake de estrés/concurrencia de `desktop_core` quedó resuelto:
   era timing del test (deadline 1.5 s bajo carga → guard 10 s), core auditado sin carrera.
4. **Vistas debug densas.** La UI del paquete oficial Blood `ui` es retenida/damage-driven; virtualizar
   listas, renderizar VRAM/mapas como texturas auxiliares y refrescar a menor cadencia/bajo demanda
   para no romper el p99 de 16.7 ms.
5. **Audio, gamepad y diálogos en hardware real.** `desktop_audio` y `desktop_gamepad` solo tienen
   tests/humo con PCM nulo y sin gamepad físico (soak 60 s PCM nulo PASS en DS/3DS/Switch con 0
   underruns/latencia 0 ms y wall p99 ~19–20 ms); faltan soak <30 ms/0 underruns 15–30 min, hotplug y
   pruebas input-to-photon en hardware real (gate real bloqueado por el host `ui` 0.0.26; proxy
   poll→present-return implementado, pero no sustituye la medida en hardware). En macOS/Windows enlazan stubs null
   (`desktop_audio_null.c`/`gamepad_null.c`: sin sonido ni gamepad) solo para compilar/chequear;
   faltan backends nativos CoreAudio/WASAPI/gamepad y verificación real de compilación/runtime.
   `desktop_dialogs` cubre ejecución argv Linux real con
   wrapper temporal (zenity/kdialog no probados en escritorio real); `osascript`/PowerShell solo se
   validan por builders; `host_env` hace fallback a `std.os.target` sin `OS`/`OSTYPE`.
   `desktop_presence_ipc` usa `discord_ipc.c` en Linux/macOS y `c/discord_ipc_null.c` en Windows
   (sin presencia); no se ha probado contra Discord real. Android
   arm64/APK real no verificado (driver `build_apk.sh` y `--check` con fixtures sintéticos
   `READY`/negativos y `verify_android.sh` PASS).
6. **Host Linux-only.** Solo el host Linux oficial del paquete Blood `ui` está verificado (requiere
   Clang 19+, `wgpu-native` v29 y paquetes dev Linux Wayland/XCB/xkbcommon/FreeType/HarfBuzz/
   Fontconfig/dbus/vulkan; en local se usó wrapper/sysroot vía `BLOOD_CC`); hosts macOS/Windows
   delgados quedan para F1 (el `ui` oficial tiene hosts Metal/AppKit y D3D12/Win32 experimentales,
   pero el runtime no está probado aquí; los paquetes propios ya compilan/chequean contra stubs
   null portables, sin sonido/gamepad nativo ni runtime real verificado) y la estrategia GPU
   (`wgpu-native` vs Metal/D3D12) debe
   decidirse antes de F3/F1.
7. **Dependencia del `ui` oficial y mantenimiento propio.** `desktop_ui` depende del paquete oficial
   Blood `ui`/`ui.tokens` fijado por `package.lock` (v0.0.26); actualizarlo requiere PR dedicado y
   verificar regresiones de API/host. La lógica/servicios propios (`desktop_ui/src/{logic,main}.blood`,
   audio, gamepad, control) se mantienen pequeños, con tests headless (`ui.Window.headless`/
   `w.step_host`), sin duplicar estado de dominio ni tres frontends divergentes.
8. **Shims nativos delgados.** El host Linux viene del `ui` oficial; los shims C propios (audio,
   gamepad, GDB socket, control UDS/HTTP, control client UDS/TCP, Discord IPC, JNI) solo cubren I/O
   del host; lógica, UI y estado en Blood. Pruebas headless/soak en los 3 OS antes de retirar Rust.
9. **Alcance no-paridad.** Gamepad, Discord, updater y gRPC no son features del Rust desktop actual o
   son opcionales; no bloquear F1/F2 por ellas salvo decisión de producto explícita. Hay piezas sin
   cablear en `desktop_ui` (`desktop_cli` y `desktop_control`; `desktop_dialogs` y presencia
   opcional ya cableados) y hotkeys no-op; 3DS/Switch en `desktop_ui` tienen loop básico/headless/bench
   + capturas/diagnostics, logging de consola (`LogBuffer`/`--log`), audio interactivo (sample
   rate del core, ajuste DS-only), Hub/recents/Settings/Saves gestionados/Log/Firmware y quick
   save/load F5/F9 genérico, más bindings de teclado desde config cargada; Debug sigue solo DS y
   Launch gated con `launch_supported=false`/no-op en consolas; audio pausado con Hub abierto y
   texto del Log sin colisión con hotkeys; no confundir cobertura de paquete con paridad de app.
10. **Integración GPU runtime bloqueada upstream.** `desktop_gpu` renderiza offscreen con readback
   CPU; el host Linux oficial de `ui` 0.0.26 no anuncia `CAP_EXTERNAL_TEX`, deja los uploads de
   texturas externas como stubs y recrea textura en cada upload de imagen raw. El present
   zero-copy/zero-recreate real requiere soporte upstream (`ui` Linux: texturas externas/
   shared-device/textura reutilizada + API same-device en `desktop_gpu`); `desktop_ui` sigue con
   upload software de UI y no hay cableado GPU runtime. Un opt-in interino por roundtrip CPU
   añadiría un segundo dispositivo WGPU/readback y seguiría recreando texturas UI: no adoptado.

## Licencias

- **Notices:** resumen de terceros y avisos por plataforma en
  `experiments/blood-dust/packages/THIRD-PARTY-NOTICES.md` (sin duplicar el texto completo).
  Dust es GPL-3.0; no hay código de Switchblade copiado/vendorizado; Blood `0.0.26` y sus paquetes
  oficiales son MIT y no se vendorizan (`package.lock` los fija); `wgpu-native` v29 es dependencia
  externa solo del host Linux (no bundleada; los hosts macOS/Windows usan frameworks/bibliotecas
  del sistema); el resto de dependencias de runtime/build las aporta la plataforma bajo sus
  propias licencias.
- **Switchblade:** referencia arquitectónica externa (<https://github.com/anomalyco/switchblade>);
  no se copia, vendoriza ni enlaza código, por lo que no hay código de Switchblade ni sus avisos en
  el repo.
- **Pila propia:** `desktop_ui` usa el paquete oficial de primera parte Blood `ui`/`ui.tokens`
  (`source: .Blood`, fijado en `package.lock` a `refs/tags/v0.0.26` commit
  `5e39bf1df33b6f948a10ad29dc8060682bf0233d`, caché `~/.cache/blood/v1/pkgs/...`), sin código
  vendorizado en el repo; su host Linux enlaza `wgpu-native` v29 y Wayland/XCB/xkbcommon/FreeType/
  HarfBuzz/Fontconfig. `desktop_audio` enlaza ALSA (`libasound2`, LGPL-2.1, dinámico) y pthread solo
  en Linux; en macOS/Windows enlaza `c/desktop_audio_null.c` sin dependencias externas.
  `desktop_presence_ipc` enlaza `c/discord_ipc.c` en Linux/macOS y `c/discord_ipc_null.c` en Windows;
  `desktop_control_client_ipc` enlaza pthread (sockets POSIX);
  `desktop_gamepad` usa `evdev` sin dependencias externas en Linux y `c/gamepad_null.c` en
  macOS/Windows; el shim SDL2 de fallback
  (`packages/desktop`) enlaza SDL2 (`-lSDL2`, zlib). `desktop_dialogs` invoca
  zenity/kdialog/osascript/PowerShell del sistema sin enlazarlos; `desktop_png` (deflate propio,
  sin zlib)/`desktop_web`/`desktop_input`/`desktop_log`/`desktop_presence`/`desktop_recents`/
  `desktop_firmware` son Blood puro.
- **`desktop_gpu`:** spike standalone con `wgpu-native` v29 (MIT/Apache-2.0), no enlazado en
  `desktop_ui` (que usa el host GPU del `ui` oficial); fijar versión/ABI al integrarlo. Los templates
  de `platform/{macos,windows}` no bundlean wgpu-native (hosts nativos Metal/D3D12 del `ui`).
- **Fallback/oráculo Rust:** SDL2 (zlib) en el shim Blood actual; `winit`/`wgpu`/`imgui`/`cpal`/
  `discord-rpc` (MIT/Apache-2.0 y forks fijados en `Cargo.toml`/`Cargo.lock`) permanecen solo como
  oráculo/fallback hasta F5.
- **Pin de compilador:** Blood `0.0.26` en `workspace.blood` (más `bench.sh`, `bench_desktop.sh` y
  `tools/verify_all.sh` que lo exigen), con hashes de descarga y `std-store` fijados; CI lo cachea/verifica (clave
  `blood-toolchain-0.0.26-...` y paso `Verify Blood toolchain version` que falla si `blood --version`
  no es `0.0.26`). El pin de los paquetes oficiales `ui`/`ui.tokens` (`source: .Blood`,
  `refs/tags/v0.0.26`, commit `5e39bf1df33b6f948a10ad29dc8060682bf0233d`) está en `package.lock`, no en
  `workspace.blood`.

## Verificación reproducible

```bash
# Blood 0.0.26 (verify_desktop_ui.sh/verify_oracle.sh/soak_desktop_ui.sh/package_desktop_ui.sh/bench_desktop_ui.sh: BLOOD_026_BIN → local 0.0.26 ejecutable → blood PATH, sin validar versión; verify_all.sh/bench.sh/bench_desktop.sh exigen 0.0.26 con fallback local)
# Host Linux oficial de ui: Clang 19+, wgpu-native v29 y dev packages Wayland/XCB/xkbcommon/
# FreeType/HarfBuzz/Fontconfig/dbus/vulkan; verify_* autodetectan BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
# y sysroot /tmp/opencode/sysroot si existen (setup local, no repo).
cd experiments/blood-dust
blood check --all-errors
blood lint                         # 0 hallazgos en paquetes de la migración; workspace completo: 232 preexistentes (legacy/sin tocar)
blood test                         # Blood 0.0.26: verificación completa 938/938 passed (listed/picked=938, executed=610, cached=328, failed=0, skipped=0, refused=0); fuentes 938 bloques test (ds 176, desktop_ui 123, desktop_hub 105, desktop_saves 37, desktop_console 13, desktop_gpu 1, desktop_control 51, desktop_dialogs 24)
tools/verify_desktop_ui.sh --frames 30   # 7/7: 5 ROMs DS 30f + 3DS/Switch 5f (blood_ui_headless; 3D hash 0xbc52c854787b4034)
tools/verify_desktop_ui.sh --frames 30 --skip-consoles  # 5/5 solo ROMs homebrew DS
tools/verify_all.sh --frames 30    # Blood-only: oráculo congelado + GPU C + WASM E2E + shell E2E
tools/verify_all.sh --rust-parity  # legacy opt-in: + build/paridad 5/5 homebrew vs Rust (DUST_VERIFY_RUST=1)
tools/verify_oracle.sh             # 5/5 homebrew vs golden_oracle.json sin invocar/hashear Rust
tools/verify_oracle.sh --json     # resumen JSON; --update (manual) requiere binario Rust y hashea su sha256
tools/verify_web.sh                # build WASM + E2E core/ROMs+shell + check_static + test_server + E2E navegador CDP (--skip-build respeta DUST_WASM/DUST_ROMS_DIR; SKIP distinto de OK sin Chromium salvo DUST_REQUIRE_BROWSER=1)
tools/verify_android.sh            # stub JNI + artefactos C ABI + Android static checks + sintaxis/--help/--check de build_apk.sh offline (--skip-build; --check SKIP sin SDK/NDK/JDK/Gradle)
platform/android/build_apk.sh --check  # prereq offline (hosts Linux x86_64/macOS, Windows rechazado; versiones release exactas Blood 0.0.26/NDK API 28/SDK android-35 + build-tools 35.0.0/JDK 17+/Gradle 8.9+, fallback JDK macOS); --build/--out-dir APK real no construido aquí
tools/ci_checks.sh                 # C ABI, oráculo, C smokes (audio/gamepad/GPU/presence), web test_server, check_static, GDB/control(+ CLI E2E), desktop_ui, packaging static+smoke
tools/bench_desktop_ui.sh --headless --frames 30 --skip-build  # tabla markdown + hashes
tools/bench_desktop_ui.sh --frames 30 --runs 3 --skip-build    # con ventana (o xvfb-run -a)
tools/soak_desktop_ui.sh --headless --frames 120 --runs 2 --skip-build  # RSS/p50/p99 (sin pacing real)
tools/soak_desktop_ui.sh --soak-seconds 5 --skip-build  # soak interactivo corto (Xvfb PASS ~5001 ms, cadencia ~86 % en Xvfb); sostenido 15–30 min/hardware pendiente
tools/smoke_desktop_ui_interactive.sh --skip-build --strict  # Xvfb+xdotool: F5/F9/F12/F2/Esc, PNG 256x384 393698 B, log, diagnostics JSON; PASS local (presencia off, strace sin socket/connect Discord) y strict en CI
tools/smoke_desktop_ui_interactive.sh --console 3ds --skip-build --strict       # variante 3DS (título/ROM/diagnostics 3DS, log común)
tools/smoke_desktop_ui_interactive.sh --console switch --skip-build --strict    # variante Switch; DS/3DS/Switch verificados (env SMOKE_DESKTOP_UI_CONSOLE)
tools/package_desktop_ui.sh --version 0.1.0 --out-dir target/dist  # build completo validado: tarball ~1.6 MB, contenido, smokes extraídos 7/7, diagnostics, desktop-file-validate, install.sh --destdir, ldd limpio; CI smoke en ci_checks.sh
tools/verify_packaging_repro.sh    # PASS local: dos builds con umask 002/022 y SOURCE_DATE_EPOCH fijo, SHA-256 y bytes idénticos (el hash varía con binario/epoch: instantánea de validación, no contrato fijo), permisos normalizados (dirs/bin/install 755, docs/desktop/SVG 644)
packages/desktop_audio/build.sh             # C smoke ALSA/PCM null (Linux) + test_desktop_audio_null (build/ ignorado por .gitignore)
packages/desktop_gamepad/build.sh           # Linux evdev test_gamepad + test_gamepad_null; no-Linux solo null (build/ ignorado por .gitignore)
packages/desktop_gpu/build.sh               # C test wgpu-native (310 checks PASS de núcleo GPU) + blood test desktop_gpu (1 test VM del guard de slice)
packages/desktop_gpu_integration/build.sh   # 5/5 ROMs, 160 casos pixel-exactos + 5 hashes 1x + 49 checks host shim (30 positivos + 19 rechazos)
packages/desktop_presence_ipc/build.sh      # Linux C smoke UDS/pthreads + test_discord_ipc_null; no-Linux solo test_discord_ipc_null
packages/desktop_control_client_ipc/build.sh # C smoke UDS/TCP fake servers
packages/android_jni/build_test.sh          # shim JNI sobre C ABI host (stub tests)
platform/macos/package.sh --help            # script/template no ejecutado en macOS aquí
platform/windows/package.ps1 -Help          # script/template no ejecutado en Windows aquí

# Fallback SDL2 y benchmark (Blood-only por defecto; --with-rust compara Rust precompilado y falla si faltan los binarios)
./bench_desktop.sh --rom-homebrew --frames 30 --runs 3
./bench.sh --with-rust              # benchmark legacy Blood vs Rust (sin --with-rust sale con error)

# Gates a automatizar (F0a/F1/F2/F3):
# - hilo emu + triple buffer, p99 frame time a 59.8261 Hz, 0 allocs/recreaciones por frame
# - latencia <30 ms y 0 underruns de audio en soak 15-30 min; input-to-photon vs SDL2
#   (gate real bloqueado por el host ui 0.0.26; proxy poll→present-return implementado aparte)
# - fb_hash/ram_hash/audio_hash == oráculo congelado en 5 ROMs homebrew + checkpoints comerciales
# - soak 1h (RAM plana); pixel-diff/SSIM y >=90% FPS 3D (F3)
```

Referencias: `frontend/desktop/`,
`experiments/blood-dust/packages/{desktop,desktop_*,android_jni,ds,ctr,nx,cabi,wasm,common}/`,
índice de paquetes `experiments/blood-dust/packages/README.md`,
`experiments/blood-dust/platform/`, `experiments/blood-dust/tools/`,
`experiments/blood-dust/bench_desktop.sh`, `experiments/blood-dust/README.md`,
`docs/blood-desktop-web-android.md`.
