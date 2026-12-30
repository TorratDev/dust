# Dust Blood WASM Web Shell

Standalone browser player for `dust_blood.wasm` — a zero-import WebAssembly bundle exposing Dust's Blood-based **DS**, **3DS**, and **Switch** cores without `SharedArrayBuffer` or COOP/COEP headers.

## Features

- **Zero WASM imports** (verified via `WebAssembly.Module.imports(mod).length === 0` before instantiation)
- **No COOP/COEP headers required** (runs on any static HTTP server, including plain `python3 -m http.server`)
- **DS core coverage**: real `VRAMCNT` mappings for all VRAM banks A–I and `WRAMCNT` layouts 0–3, full 2D Engine A/B (BG0–3 text/affine/extended/large, OBJ normal/affine/bitmap, windows, blend/brightness, VRAM capture and 3D layer composition), 3D GX FIFO/registers + geometry + software rasterizer (textures 0–7, fog/toon/edge marking/rear-plane), real 16-channel audio DSP mixer with capture (`step_cycles`), ARM946E-S/ARM7TDMI interpreter (ARMv5TE/Thumb/CP15/MPU/TCM/aborts) with real bus/CPU timings (`timings.blood`), event-driven per-instruction scheduler (VBlank/HBlank, audio, SPI/cartridge, DMA), ARM7/ARM9 BIOS SWI HLE (including decompression) with fast paths, Slot-1 cartridge with built-in KEY1/secure-area decrypt, logical ROM padding, DsSlot DMA and backups, SPI/firmware/PMIC/TSC touch/RTC, IPC and versioned savestates (`DSSV` v8)
- **Console selector** (`Auto` by file extension, `DS`, `3DS`, or `Switch`) + compact **Open ROM** file picker (`.nds`, `.3dsx`, `.nro`, mobile-friendly `<input type="file">`) and window drag-and-drop
- **Drag & drop**: dropping files onto the page highlights a full-window drop overlay. Exactly one file is accepted per drop: `.nds`/`.3dsx`/`.nro` loads a ROM through the same path as the picker (frees the old core, creates the new one, resumes, updates status/controls, clears saved state), `.dstate` loads a saved state through the Import State flow (`importStateBytes` + `dust_wasm_load_state`), and `.sav` loads a DS battery save through the Import Battery flow (`importBatteryBytes` + `dust_wasm_battery_write`). Multiple files, unsupported extensions, empty files, oversized files (ROMs > 256 MiB, states > 64 MiB, batteries > 1 MiB), and state/battery drops without a compatible running DS core are rejected with a status error. `dragenter`/`dragover`/`drop` call `preventDefault()` so files do not navigate the browser away from the page.
- **Controls**: Pause/Resume, Reset, Save State / Load State / Export State / Import State / Clear Saved State (automatically enabled when `dust_blood.wasm` exports `dust_wasm_save_state` and `dust_wasm_load_state`; the saved state stays in browser memory and is cleared when a new ROM is loaded), DS battery backup type selector (`Auto`, `None`, `EEPROM4K`, `FRAM8K`, `FRAM64K`, `FRAM128K`, `FLASH256K`, `FLASH512K`, `FLASH1M`), Import / Download / Clear Battery, Screenshot, and 60-frame self-test (`ds_wasm_60f`, `ctr_wasm_60f`, `nx_wasm_60f`)
- **Screenshots**: the Screenshot button (enabled once a ROM/core is running) downloads the current canvas as `dust-<rom>-<timestamp>.png` through the same temporary-anchor pattern as state/battery downloads. It prefers `canvas.toBlob(..., "image/png")` and falls back to `canvas.toDataURL("image/png")` (data URL anchor) when `toBlob` is unavailable; missing canvas/PNG APIs or empty captures report `Screenshot error: ...` in the status line. The WebGL2 context uses `preserveDrawingBuffer: true` so async PNG capture reads the displayed frame instead of a cleared/black buffer (small performance/memory trade-off).
- **State files**: Export State downloads the current saved-state buffer as `dust-<rom>-<timestamp>.dstate` (Blob + `URL.createObjectURL` + anchor download). Import State accepts `.dstate`/`.bin` files (up to 64 MiB; typical DS state ~7.5 MB), validates non-empty size, loads immediately through `dust_wasm_load_state`, and stores the imported bytes as the current saved state. Dropping a `.dstate` file uses the same validation/load flow. Empty/oversized files and invalid state headers/versions are reported in the status line; `dust_wasm_load_state` remains the final validator.
- **Battery saves**: DS Slot-1 EEPROM/FRAM/FLASH backup is exposed through `dust_wasm_set_backup`, `dust_wasm_backup_kind`, `dust_wasm_battery_size`, `dust_wasm_battery_read` and `dust_wasm_battery_write`. On ROM load the core auto-selects a backup type from the embedded game_db (unknown/homebrew ROMs start with `None`); selecting a concrete type in the Battery dropdown calls `dust_wasm_set_backup` (filling the new backup with `0xFF`), while `Auto` re-applies the ROM's auto-detected type. Import Battery reads a `.sav` (up to 1 MiB, non-empty), validates its size against `dust_wasm_battery_size`, and writes it with `dust_wasm_battery_write`. Download Battery reads the current backup bytes and downloads `dust-<rom>-<timestamp>.sav` through the same Blob/anchor helper as states. Clear Battery resets the configured backup to `0xFF`. All battery controls are DS-only and feature-detected; the live telemetry shows the active type and byte size.
- **Input**: keyboard (desktop UI layout), standard-mapping gamepad polling with deadzone/clamped axes (left stick drives D-pad on DS), mouse/touch bottom-screen DS touchscreen input, and optional on-screen touch controls (D-pad, face buttons, L/R, Start/Select) shown on coarse-pointer or narrow screens
- **Installable PWA / offline shell**: `manifest.webmanifest` (standalone display, theme/background colors, SVG icon), `sw.js` cache-first service worker for the shell assets and `dust_blood.wasm`, and safe-area-aware mobile layout with responsive canvas sizing and `touch-action: none` on the canvas. `Install App` stays hidden until `beforeinstallprompt` (deferred prompt, click calls `prompt()`/`userChoice`, `appinstalled` hides it), and `Update & Reload` appears when a new service worker reaches `installed` under an existing controller (click posts `SKIP_WAITING`; `controllerchange` reloads once, skipping the initial `clients.claim()`).
- **Live telemetry**: active console, total frame count, rolling FPS, framebuffer size/hash, and audio format/activity (source rate -> AudioContext rate, `active` / `silent`), plus a `role="status"` live region for status/errors
- **Video & audio**: WebGL2 RGBA8 fullscreen quad blitter (with Canvas2D fallback and packed 3DS top/bottom screen staging) + `AudioWorklet` stereo PCM ring buffer (`audio-worklet.js`) with linear resampling from the core rate (DS 32768 Hz, 3DS 32728 Hz, Switch 48000 Hz) to the AudioContext rate; silent frames are not posted and underruns emit silence. On ROM load `app.js` bounds `audioCtx.resume()` with a 250 ms race (timer cleared in `finally`) so an autoplay-pending context does not hang loading, while audio still resumes when the browser allows it. If still suspended after that race, it installs persistent context-scoped `pointerdown`/`keydown`/`touchstart` gesture listeners that retry resume across gestures with a 500 ms bounded wait and attempt tokens (so a pending promise cannot wedge future gestures), deduplicates resume per context, shares an in-flight initial resume/timer across overlapping ROM loads (one `ctx.resume()`, one gesture fallback), cleans up timers, does not re-arm on repeated ROM loads, and removes gesture listeners only when the context reaches running, is replaced, or `addModule` fails (core reset/`freeCore` preserves the audio context and pending gesture listeners for replay); if `addModule`/worklet creation fails, `audioCtx`/`audioNode` reset and the failed context closes so a later init can retry.
- **Safe buffers**: `dust_wasm_run_frame` zero-fills unused audio/framebuffer tails in WASM, and `app.js` also zero-fills/clamps the PCM copy before posting

## DS modules (`experiments/blood-dust/packages/ds/src/`)

| Module | Responsibility |
| --- | --- |
| `core.blood` | `DsCore` (`from_bytes`, `run_frame`, `reset`, `save_state`/`load_state`, memory accessors) |
| `memory.blood`, `wram.blood` | DS memory map, VRAMCNT A–I, WRAMCNT layouts, I/O, DMA, timers, IRQ, IPC, Div/Sqrt |
| `peripherals.blood` | `.nds` direct-boot loader, header CRC-16, scanline timing, metadata |
| `arm_cpu.blood`, `arm9_interp.blood` | ARM946E-S/ARM7TDMI interpreter (ARMv5TE/ARMv4T, Thumb, CP15, MPU, TCM, aborts, HLE) and ARM9 benchmark ROM |
| `gpu2d.blood` | 2D Engine A/B: BG0–3 modes 0–6, OBJ, windows, blend/brightness, capture, 3D composition |
| `gpu3d.blood`, `gpu3d_{io,matrix,geom,raster}.blood` | GX FIFO/registers, matrix stacks, geometry/lighting/clipping, software rasterizer |
| `audio.blood`, `spu.blood` | 16-channel DSP mixer (PCM8/PCM16/ADPCM/PSG), capture units, cycle-driven `step_cycles` |
| `bios_hle.blood`, `cartridge.blood`, `spi_firmware.blood` | SWI/IRQ HLE + decompression, Slot-1/KEY1/backups, SPI/firmware/PMIC/TSC touch/RTC |
| `timings.blood` | Real ARM9/ARM7 bus, fetch, data, DMA, TCM and CP15 cycle timings |
| `savestate.blood` | Versioned (`DSSV` v8, adds `div_due`/`sqrt_due` for DIV/SQRT busy deadlines; v7 no longer loads) state serialization for all core subsystems |

The workspace currently has **933** Blood `test` blocks in source (audit JSON `blood_totals.tests` = 933; `ds` 176, `desktop_ui` 122, `desktop_hub` 101, `desktop_saves` 37, `desktop_console` 13, `desktop_gpu` 1, `desktop_control` 51, `desktop_dialogs` 24), and the last complete verified workspace `blood test` run passed **933/933** (listed/picked=933, executed=605, cached=328, `failed=0`, `skipped=0`, `refused=0`; `blood check --all-errors` OK, `blood lint` 0 findings in touched/new migration packages, while the full workspace has 232 pre-existing findings in legacy/untouched packages). This includes `packages/ds` tests (audio-boundary, DMA 16-bit readback/write, transient audio-restart, timed-DMA, DIV/SQRT busy/deadline and GX FIFO IRQ/SWAP_BUFFERS). Counts are snapshots; see `packages/README.md` for the per-package breakdown. (The earlier `208`/`210` figure was a historical `packages/ds` snapshot, not the current workspace total.)

### Current DS limitations

- **Commercial encrypted ROM initial support**: `pokemon-heartfelt-gold.nds` (KEY1, no external BIOS) boots and shows the 2D/3D intro; at frames 500/600/650/700/758 `fb_hash` and `audio_hash` match Rust exactly, while Main RAM still has 5–14 byte differences. Full RAM parity and a complete frame-by-frame sweep of commercial ROMs remain pending.
- `0x04100010` is only peeked by immutable `ds_mem_read32`; full data-port consumption is available via `ds_mem_read_cart_data32`.
- Automatic backup selection uses the ROM game_db table; unknown/homebrew titles default to `None` and can be configured explicitly via the web Battery selector / `set_backup` / `ds_cart_new_with_save`.
- Display mode 3 (main memory display) is unimplemented and capture source B display FIFO is pending.
- MPU/CP15 and fine timing/audio edge cases still need refinement; `ref660.nds` parity matches Rust **frame by frame at frames 1..1218 with 0 frames differing** in `fb`, RAM, audio and `samples` (including the former transient windows 37–43, 602–618 and 1119–1134, and checkpoint 1041), after fixing DMA HBlank/VBlank (now charges bus cycles and advances services), ARM9 DIV/SQRT busy bit (delays 36/68/26) and DMA 16-bit readback/write plus the audio stop/start edge between samples (`audio_restart_mask`). Frames beyond 1218 are not claimed as covered by this verification.

## Build `dust_blood.wasm`

From `experiments/blood-dust`:

```bash
blood build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o target/dust_blood.wasm
```

(Or run `./bench.sh --with-rust`, which builds `target/dust_blood.wasm` alongside the legacy native Blood vs Rust benchmarks; `bench.sh` requires `--with-rust` or `BENCH_WITH_RUST=1`.)

You can verify zero imports and the handle lifecycle headlessly in Node.js:

```bash
node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm
```

To validate the five homebrew DS ROMs (`homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`, `homebrew_ds_affine.nds`, `homebrew_ds_3d.nds` in the WASM E2E script and native parity suite) and boot this web shell headlessly (Node 22):

```bash
python3 tools/gen_homebrew_roms.py target/roms   # or point DUST_ROMS_DIR at existing ROMs
node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm
```

`run_e2e_wasm_rom.mjs` runs 30 input-driven frames per ROM (all 5 homebrew ROMs, 2D + 3D) and checks `fb_hash`, `audio_hash`, `audio_samples` (silent DS audio) and `ram_hash` through the `dust_wasm_main_ram(handle, out)` export (`ram_checked=1`; prints `RAM_CHECK skipped=1` if the export is absent). Per ROM it also sets EEPROM4K backup (`dust_wasm_set_backup`/`backup_kind`/`battery_size` = 512), exercises battery write/read round-trip and bad handle/size/buffer errors, saves state at frame 30, advances 8 frames, perturbs the core (including the battery), loads the saved state, replays the same 8 frames and checks framebuffer/main-RAM/audio/state/battery bytes match (`SAVESTATE_E2E ... battery=1 ok=1`). `run_e2e_wasm.mjs` checks the savestate ABI's size query, too-small-buffer `-2`, invalid-state/bad-handle errors and full round-trip, plus the battery ABI (`set_backup` EEPROM4K, size 512, initial `0xFF`, pattern write/read, bad handle/kind/size/buffer errors, savestate preservation and stale-handle errors after destroy). It then boots `app.js` in a Node VM with DOM/WebGL/`getGamepads`/`Blob`/`URL` stubs (plus minimal drag/drop/DataTransfer/classList mocks) on `homebrew_ds_bg4.nds`: `SHELL_E2E` checks the 256×384 texture contains non-uniform pixels, and `SHELL_STATE_E2E` drives keyboard/gamepad/on-screen touch input, pause/resume, reset, Save/Load State UI, Export State download (filename/bytes), Clear Saved State, and Import State (valid `.dstate`, invalid state, empty file, helper validation) (including a mocked `-1` load failure, exact resave bytes, replay determinism, and clearing the saved state after loading another ROM), battery UI (type select EEPROM4K/None/FRAM8K/Auto, `.sav` import size/empty errors, Download Battery filename/bytes, Clear Battery `0xFF` bytes, dropped `.sav` load and oversized rejection), plus `classifyDroppedFile` (ROM/state/battery/uppercase/unsupported/empty/oversized), drag overlay classes/`preventDefault`/no-DataTransfer guards, and drop paths (multiple/unsupported/oversized rejection, `.dstate` load, `.sav` load, ROM load), screenshot capture (`screenshotFilename`, `toBlob` PNG download, `toDataURL` fallback, empty-capture/unsupported-format/missing-API errors), and PWA install/update UX (`beforeinstallprompt` -> Install click `prompt()`/`userChoice`/`appinstalled`, `updatefound` -> waiting worker -> `SKIP_WAITING` -> single `controllerchange` reload, undefined-API guards; `SHELL_STATE_E2E ... screenshot=1 pwa=1`) and checks no JS exceptions or stale handles.

Other useful commands (from `experiments/blood-dust`):

```bash
tools/verify_all.sh                                   # Blood-only: check + tests + frozen oracle + GPU C/integration + WASM E2E (11 rows)
tools/verify_all.sh --quick                           # 5 frames/ROM, no WASM/oracle (Blood-only)
tools/verify_all.sh --rust-parity                     # legacy opt-in: + build/5-ROM Blood vs Rust parity
./bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 1  # legacy interleaved Blood vs Rust on the 5 DS ROMs (4 2D + 3D)
./bench.sh --with-rust --rom-only --rom /path/game.nds --rom-frames 30 --runs 3
python3 tools/compare_roms.py --require-all --frames 30 target/roms/homebrew_ds.nds
```

Known parity hashes (30 frames, Blood native = Rust; the WASM E2E covers all five ROMs):

| ROM | `fb_hash` | `ram_hash` | `audio_hash` | `audio_samples` |
|---|---|---|---|---|
| `homebrew_ds.nds` | `0xd441745aa1af2325` | `0x9b79f9d4d797d648` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_bg4.nds` | `0x85b79a202ddf56aa` | `0xea132a7998f7864a` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_obj.nds` | `0x9a024109e3df4494` | `0xe58ca7d9e4a44d91` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_affine.nds` | `0x4bb1203367c3b2b8` | `0x4e50d1cf4d6697af` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_3d.nds` | `0xbc52c854787b4034` | `0x79a86007adf5db9d` | `0x5ed6b8c6a1c4c415` | 32822 |

Savestate-enabled build (`--opt 3 --lto full`): `target/dust_blood.wasm`, **974,632 B** (current local verification snapshot; the size and sha256 may change on rebuilds), sha256 `9b4794ff97853f3d4d165de9630a2808e85dec7420a179f18a82c7021e8a5604`; E2E result `E2E_OK roms=5 frames=30 ram_checked=1 savestate_checked=1 battery_checked=1 shell=1`. Copy to `packages/wasm/web/dust_blood.wasm` with the command under Serve Locally to refresh the static shell bundle.

The `homebrew_ds_bg4/obj/affine` ROMs exercise the 2D renderer (4bpp BG tiles, OBJ sprites, affine BG2/BG3), `homebrew_ds_3d.nds` exercises the 3D GX geometry + software rasterizer (textured 4bpp quad rebuilt with `SWAP_BUFFERS` each frame over a BG1 fallback; `rust-bench` wires the real `dust-soft-3d` renderer), while `homebrew_ds.nds` covers the base ALU/DMA/VRAM/audio path. Real-ROM parity is 5/5 (`MATCH` across `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples`, `console`, `name`, `frames`, `state_hash`); the real `ref660.nds` ROM also matches **frame by frame at frames 1..1218 with 0 frames differing** in `fb`, RAM, audio and `samples` (former transient windows 37–43, 602–618 and 1119–1134 and checkpoint 1041 now match; fixes: DMA HBlank/VBlank bus-cycle charging and service advancement, ARM9 DIV/SQRT busy delays 36/68/26, plus DMA 16-bit readback/write and audio restart edge `audio_restart_mask`). Frames beyond 1218 are not claimed as covered by this verification. Final native ROM benchmark (`taskset -c 0,2 ./bench.sh --with-rust --rom-homebrew --rom-frames 30 --runs 5`; `--with-rust` is now required for the legacy bench, interleaved median, release `--opt 3 --lto full` / `target-cpu=x86-64-v3`, 2026-12-27, desktop load average ≈1.94): 2D **4.421 ms/f Blood vs 1.801 ms/f Rust** (**0.41x** geomean; per-ROM 0.38–0.46x), 3D **4.073 vs 3.348 ms/f** (**0.82x**), all 5 ROMs **0.47x** geomean; `ref660.nds` **120f 19.594 vs 5.758 ms/f (0.29x)** and **1200f 9.750 vs 3.889 ms/f (0.40x)**. See `experiments/blood-dust/README.md` for the parity and `ref660.nds` tables.

## Serve Locally (No COOP/COEP Headers)

Copy the compiled module next to `index.html` and serve the directory with any plain static server:

```bash
cp experiments/blood-dust/target/dust_blood.wasm experiments/blood-dust/packages/wasm/web/dust_blood.wasm
python3 -m http.server 8080 --directory experiments/blood-dust/packages/wasm/web
```

Or use the bundled stdlib dev server (defaults: `--host 127.0.0.1`, `--port 8080`, `--directory` = script dir; see `--help`):

```bash
python3 experiments/blood-dust/packages/wasm/web/server.py
# or from this directory: python3 server.py --port 8080
```

Then open `http://localhost:8080` in a browser. No `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy` headers are needed. `server.py` sends `Cache-Control: no-store` and `X-Content-Type-Options: nosniff` on all responses and serves correct MIME types (`.wasm` `application/wasm`, `.webmanifest` `application/manifest+json`, `.js` `text/javascript`, `.svg` `image/svg+xml`, `.json` `application/json`, `.dstate`/`.sav` `application/octet-stream`). Service workers work on `http://localhost`; production PWA install requires HTTPS.

## PWA, Offline and Mobile

The shell is an installable PWA when served over `http://localhost` or HTTPS (service workers do not register on `file://`):

- `manifest.webmanifest` declares the app name `Dust Blood`, standalone display, `./` start URL/scope, dark `#0e1015` background/theme colors, and `icons/icon.svg` (any/maskable).
- `sw.js` precaches `./`, `index.html`, `app.js`, `audio-worklet.js`, `manifest.webmanifest`, `icons/icon.svg`, and `dust_blood.wasm`. Fetch handling is cache-first for same-origin `GET` requests only (non-GET and cross-origin requests pass through untouched), with network fallback and a cached `index.html` / `503 Offline` response when offline. `clients.claim()` takes control on activation and a `SKIP_WAITING` message supports immediate updates.
- **Updating the shell or WASM**: bump `CACHE_NAME` in `sw.js` (currently `dust-blood-v6`) when `index.html`, `app.js`, `audio-worklet.js`, or `dust_blood.wasm` changes; old `dust-blood-*` caches are removed on activation. The cache is versioned per origin, so a browser holding an old build stays offline-capable on that build until the new service worker activates.
- `app.js` registers `./sw.js` only when `serviceWorker` is available and the page protocol starts with `http`; failures are swallowed so the shell still runs without a service worker (including the Node VM E2E harness). `setupInstallPrompt` and `setupSwUpdate` accept injected objects so the install/update flows are testable without browser APIs: the Install button appears on `beforeinstallprompt` and hides after `prompt()`/`userChoice` or `appinstalled`; a new worker reaching `installed` while `navigator.serviceWorker.controller` exists shows `Update & Reload`, clicking posts `{type: "SKIP_WAITING"}` to the waiting worker, and `controllerchange` reloads at most once (only when reload is available; initial controller acquisition does not reload).
- **Mobile layout**: the canvas scales to fit the viewport while preserving its console aspect ratio (DS 256×384 portrait, 3DS 400×480, Switch 1280×720), uses `touch-action: none` to block page scroll/zoom while touching the canvas, respects safe-area insets, and wraps controls/status text. On touch/narrow screens (`pointer: coarse`, `hover: none`, or width ≤700px), on-screen controls appear below the canvas; they do not overlap the canvas, so the DS bottom-screen touchscreen mapping on the canvas is unchanged. The **Open ROM** `<input type="file" accept=".nds,.3dsx,.nro">` picker is always visible for mobile/desktop file selection; drag & drop is an additional desktop convenience (touch devices use the picker).
- **Real browser check**: `node packages/wasm/web/tests/test_browser.mjs` (Node 22, zero dependencies, raw CDP) drives Brave/Chrome/Chromium found via `DUST_BROWSER_BIN` or PATH against an isolated temporary shell copy, `server.py`, browser profile and download dir. It verifies service-worker registration/control, the cache (`dust-blood-v6`) and all precached shell assets, manifest and installability errors, offline reload after stopping the server, ROM loading via `DataTransfer`, frame advance, save/load state, a downloaded PNG screenshot (`dust-homebrew_ds-*` filename asserted) with valid signature, and zero uncaught `Runtime.exceptionThrown` events. It also stubs a suspended `AudioContext`/`AudioWorkletNode` to assert bounded 250 ms initial resume, no re-arming on repeated ROM loads, actual gesture listener add/remove, 500 ms pending timeout retry, rejection fallback, `addModule` failure context close/reset/retry, and overlapping ROM loads sharing one pending resume/timer, one `ctx.resume()` and one gesture fallback/cleanup. Optional positional `[wasm] [rom]` arguments take precedence over `DUST_WASM`/`DUST_ROM` (CI uses positional arguments). It reads the CDP endpoint from `DevToolsActivePort` with stderr fallback and cleans up browser/server/temp on SIGINT/SIGTERM (exit 130/143). Without a Chromium browser it prints `SKIP` and exits 0; `DUST_REQUIRE_BROWSER=1` makes that a failure, while an invalid/non-executable explicit `DUST_BROWSER_BIN` exits 1 regardless. `tools/verify_web.sh` runs it after the server tests (`DUST_WASM`/`DUST_ROM`; `--skip-build` respected), reports browser `SKIP` distinctly from `OK`, respects caller `DUST_WASM`/`DUST_ROMS_DIR` under `--skip-build` (build mode uses freshly built target paths), and prints normal `RESULT: FAIL` when ROM generation fails. Verified: Brave direct PASS, `verify_web.sh --skip-build` PASS, browser-less PATH `SKIP` PASS, `DUST_REQUIRE_BROWSER=1` FAIL, custom `DUST_WASM`/ROM paths PASS, forced ROM failure `RESULT: FAIL`, SIGTERM cleanup exit 143 no leftovers. CI runs this browser stage after the WASM Node E2E when Blood is available (`browser-actions/setup-chrome@v1` with `install-dependencies: true`, then `DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm target/roms/homebrew_ds.nds` from `experiments/blood-dust` with `DUST_BROWSER_BIN` from the `chrome-path` output; workflow YAML/run blocks validated locally, Actions not executed locally); real PWA OS install, Firefox and Safari remain manual/unverified, including real Safari/Firefox autoplay gesture behavior (only stubbed suspended-audio behavior is automated).
- **Limits**: offline play requires loading the shell once while online; ROMs are local files and are never cached; the service worker does not cache `POST`/range requests; the manifest icon is SVG (some older platforms may not generate a raster home-screen icon); service workers and install prompts depend on browser/HTTPS support. Save/Load State itself stays in browser memory only; Export/Import State moves that saved-state file through the browser's local download/upload controls (no network), and imported files are capped at 64 MiB with typical DS states around 7.5 MB. Screenshot downloads the canvas as a local PNG (no network); capturing the WebGL2 canvas requires `preserveDrawingBuffer: true`, which is enabled with a small performance/memory cost. DS battery saves live in the core's cartridge backup memory (included in savestates); Import/Download Battery moves `.sav` files through the browser's local upload/download controls (no network), capped at 1 MiB and validated against the active backup size (512 B to 1 MiB). Drag & drop accepts exactly one file at a time: ROMs (`.nds`/`.3dsx`/`.nro`) are capped at 256 MiB, saved states (`.dstate`) at 64 MiB, battery saves (`.sav`) at 1 MiB; larger/empty/unsupported/multiple drops are rejected with a status error. ROM data is copied into WASM memory for the core, so memory use depends on the browser/device (iOS/Safari and large ROMs or ~7.5 MB states can be slow or memory-constrained on low-end mobile devices).

Static shell/PWA checks run without a browser: `python3 packages/wasm/web/check_static.py` (from `experiments/blood-dust`) validates required files, manifest/icon integrity, `index.html` references and `app.js` IDs/on-screen controls, `sw.js` cache version/precache/lifecycle, README cache-version/controls sync, forbidden remote URLs/eval, and JS syntax via `node --check` when Node is available (`--help` for usage). It exits 0 with `PASS:` lines or non-zero with `FAIL:` details. Runtime server checks run with `python3 packages/wasm/web/tests/test_server.py` (from `experiments/blood-dust`): starts `server.py` on an ephemeral port and validates status/MIME/cache headers for shell assets, `HEAD`, traversal/unknown-path rejection, and clean SIGINT shutdown. Real-browser Chromium checks run with `node packages/wasm/web/tests/test_browser.mjs` (see PWA section and `tools/verify_web.sh`); Firefox/Safari and real OS PWA installation are still manual/unverified.

> **Note on Save/Load State:** `dust_blood.wasm` exports `dust_wasm_save_state(handle, out_ptr, out_len, needed_ptr, needed_len)` and `dust_wasm_load_state(handle, data_ptr, data_len)` using the same two-phase ABI as `packages/cabi`: saving with an empty/small buffer writes the required byte size as `u64` to `needed_ptr` and returns `-2`; saving into a sufficiently large buffer returns `0`; loading returns `0` on success (transactional validation rejects invalid magic/version/truncation); bad/stale handles return `-1`. `app.js` feature-detects these exports, so the Save State / Load State / Export State / Import State / Clear Saved State buttons are enabled for DS, 3DS and Switch cores. The save query/copy is done with temporary `blood_alloc` buffers that are always freed; the copied bytes live in JS memory only, errors are reported in the status line, and loading a new ROM clears the saved state. Load State and Import State also clear touch input, reset frame pacing and reset queued audio so the restored core state is not mixed with old host buffers. Export uses `exportStateBlob`/`stateFilename` with `Blob`, `URL.createObjectURL` and a temporary anchor (revoking the URL afterwards); Import uses `importStateBytes` with `File.arrayBuffer()` and a `FileReader` fallback, and stores the loaded bytes as the current saved state.

> **Note on Screenshots:** `screenshotFilename(romName, timestamp)` produces `dust-<sanitized-rom>-<timestamp>.png`; `captureScreenshot(canvas, getRomName)` awaits `canvas.toBlob(cb, "image/png")` and falls back to `canvas.toDataURL("image/png")`, returning `{ filename, blob }` or `{ filename, dataUrl }`. The Screenshot button is disabled until a ROM is loaded and reports capture/download failures via the status line.

> **Note on Battery Saves:** `dust_blood.wasm` exports `dust_wasm_set_backup(handle, kind)`, `dust_wasm_backup_kind(handle)`, `dust_wasm_battery_size(handle)`, `dust_wasm_battery_read(handle, out_ptr, out_len)` and `dust_wasm_battery_write(handle, data_ptr, data_len)`. Kinds match `dust_ds.DS_CART_BACKUP_*`: `0` none, `1` EEPROM4K (0x200), `2` FRAM8K (0x2000), `3` FRAM64K (0x10000), `4` FRAM128K (0x20000), `5` FLASH256K (0x40000), `6` FLASH512K (0x80000), `7` FLASH1M (0x100000). `set_backup` returns `0` success, `-1` bad handle, `-2` bad kind or unsupported (non-DS) core, and resets the backup memory to `0xFF`; `backup_kind` returns the kind (`0` for non-DS) or `-1` for a bad handle; `battery_size` returns the byte size (`0` for none/non-DS/bad handle); `battery_read` copies bytes into `out_buf` and returns the copied byte count, `-1` bad handle, or `-2` too-small buffer/unsupported core; `battery_write` returns `0` on exact-size write, `-1` bad handle, or `-2` size mismatch/unsupported core. The shell feature-detects these exports, exposes DS battery controls only for DS cores, and uses temporary `blood_alloc` buffers that are always freed.

## Keyboard Controls

| Key | Button |
| --- | --- |
| Arrow keys | D-Pad |
| `X` / `Z` | A / B |
| `S` / `A` | X / Y |
| `Q` / `W` | L / R |
| `Enter` / `Space` | Start |
| `Tab` / `Right Shift` | Select |

## Gamepad Controls

Standard-mapping gamepads are polled each frame via `navigator.getGamepads()`: buttons 0–3 = A/B/X/Y, 4/6 = L, 5/7 = R, 8/9 = Select/Start, 12–15 = D-Pad, and analog sticks are deadzoned/clamped to signed 16-bit axes (the left stick also drives D-Pad bits on DS).

## On-Screen Touch Controls

When the viewport is narrow (≤700px) or the pointer is coarse (phone/tablet), buttons appear below the canvas: D-pad arrows, X/Y/A/B face buttons, L/R, and Start/Select. They use pointer events with per-pointer tracking (multi-touch safe) and are OR'd into the same input mask as keyboard and gamepad. Dragging on the canvas still drives the DS touchscreen on the bottom half of the display; the overlay never covers the canvas.

## Comparison with `frontend/web` (`deploy-web.yml`)

| Aspect | `experiments/blood-dust/packages/wasm/web` | `frontend/web` (`deploy-web.yml`) |
| --- | --- | --- |
| **Core implementation** | Blood (`dust_wasm`, `caps: []`) | Rust (`dust-core`, `wasm-pack`) |
| **Consoles** | DS, 3DS, Switch | DS only |
| **WASM imports** | **0 imports** | Web/JS glue imports + `wasm-bindgen` |
| **COOP / COEP headers** | **Not required** (single-threaded, no `SharedArrayBuffer`) | **Required** (`same-origin` / `require-corp` in `src/_headers`, `src/index.html`, and `webpack.config.js`) |
| **Toolchain & bundler** | `blood build` + plain static ES modules (no npm/webpack) | Rust `nightly` (`-Zbuild-std=panic_abort,std`) + `wasm-pack` + `webpack` + TypeScript |
| **Runtime architecture** | Direct main-thread module + `AudioWorklet` | Multi-worker (`ui`, `emu`, `renderer_3d` web workers) |
| **CI deployment** | Standalone experimental shell (does not affect `deploy-web.yml`) | Built & deployed to `web-deploy` branch by `.github/workflows/deploy-web.yml` |
