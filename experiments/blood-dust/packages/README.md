# Blood Dust packages

Index of all 40 directories under `experiments/blood-dust/packages/`. Names below
come from each `package.blood`; `android_jni` and `desktop_gpu_integration` have no
`package.blood` and are standalone C/Kotlin harnesses rather than workspace Blood
packages.

## Quick start

Run from `experiments/blood-dust/`.

### Requirements

- **Blood `0.0.26`** (`workspace.blood` fixes `toolchain: "0.0.26"`). Resolver behavior:
  - `verify_all.sh`, `bench.sh`, `bench_desktop.sh`: require exact `0.0.26`,
    probing `BLOOD_026_BIN` → `blood` on `PATH` → `/tmp/.../0.0.26/blood` →
    `~/.blood/bin/blood`; fail if only another version exists. A relative
    `BLOOD_026_BIN` resolves against the caller's cwd (`verify_all.sh` and
    `bench_desktop.sh` anchor it to the caller cwd before changing to the
    experiment directory). Paths are
    canonicalized (`readlink -f`/`realpath`/`python3`/portable `pwd -P`+symlink
    fallback); resolving the local `0.0.26` toolchain (even through a symlinked
    `/tmp`, e.g. `/private/tmp` on macOS) exports `BLOOD_STD_STORE` to its
    canonical `std-store` unless the caller already set it.
  - `verify_web.sh`: `BLOOD_026_BIN` → `/tmp/.../0.0.26/blood` → `PATH` →
    `~/.blood/bin/blood`; accepts any executable `blood` (no version check) and
    ignores `BLOOD_BIN`.
  - `verify_oracle.sh`, `verify_desktop_ui.sh`, `bench_desktop_ui.sh`,
    `soak_desktop_ui.sh`, `package_desktop_ui.sh`: `BLOOD_026_BIN` →
    `/tmp/.../0.0.26/blood` → `PATH`; accept any executable `blood` (no version check)
    and ignore `BLOOD_BIN`.
  - `verify_android.sh`, `ci_checks.sh`: accept both `BLOOD_BIN` and `BLOOD_026_BIN`
    (`BLOOD_BIN` first) → `/tmp/.../0.0.26/blood` → `PATH` → `~/.blood/bin/blood`;
    accept any executable `blood` (no version check; `platform/android/build_apk.sh
    --check` still validates exact `0.0.26` as a preflight `SKIP`).
  - `platform/macos/package.sh` and `platform/windows/package.ps1` use `BLOOD_BIN` or
    `PATH`.
  Other scripts default `BLOOD_TOOLCHAIN=local`; `verify_all.sh`/`bench.sh` do not set
  `BLOOD_TOOLCHAIN`. CI sets `BLOOD_TOOLCHAIN=local` at job level and `BLOOD_CC: clang-19`
  per step only on typecheck/tests, the `desktop_ui` build, and `ci_checks`; it caches
  `~/.blood` with key `blood-toolchain-0.0.26-...` and fails in
  `Verify Blood toolchain version` if `blood --version` is not `0.0.26`. CI installs
  `xdotool` and runs `smoke_desktop_ui_interactive.sh --skip-build --strict` (DS; 3DS/Switch
  selectable with `--console`/`SMOKE_DESKTOP_UI_CONSOLE`); WASM builds
  use `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`.
- **Official Blood `ui` / `ui.tokens`** are **not vendored**. `package.lock` pins them
  (and transitive `abi`, `color`, `gpu`, `motion`, `ui.authority`, `ui.doc`,
  `ui.handoff`, `ui.render_plan`) to Blood tag `refs/tags/v0.0.26`, commit
  `5e39bf1df33b6f948a10ad29dc8060682bf0233d`, in the Blood package cache
  (`~/.cache/blood/v1/pkgs/...`). Keep `package.lock` in sync when using the official
  UI.
- **Linux host for `ui`**: Clang **19+** (C23 `#embed` in the `ui` Linux host),
  `wgpu-native` **v29**, and dev packages for Wayland/XCB/xkbcommon/FreeType/
  HarfBuzz/Fontconfig/dbus/vulkan (`libwayland-dev`, `libxcb1-dev`,
  `libxcb-randr0-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libfreetype-dev`,
  `libharfbuzz-dev`, `libfontconfig-dev`, `libdbus-1-dev`, `libvulkan-dev`,
  `wayland-protocols`). `xvfb-run` + `mesa-vulkan-drivers` are used for the windowed
  smoke; `Xvfb`/`xvfb-run` + `xdotool` + `python3` are used for the interactive smoke. A local
  Clang 19/wgpu-native wrapper and sysroot under `/tmp/opencode/...`
  are autodetected by the scripts when present (environment setup, not repo code).
- Also needed per package: ALSA dev (`libasound2-dev`) for `desktop_audio` on Linux
  (macOS/Windows link the null backend `c/desktop_audio_null.c`), SDL2 dev for legacy
  `desktop`, Node 22 for WASM E2E, Python 3 for tooling/smokes. The optional web
  browser E2E uses Brave/Chrome/Chromium (`DUST_BROWSER_BIN` or PATH; skipped if
  absent unless `DUST_REQUIRE_BROWSER=1`; `verify_web.sh` reports that as `SKIP`,
  distinct from `OK`). In CI, after the WASM Node E2E and
  when Blood is available, `Setup Chrome for WASM browser CDP E2E` uses
  `browser-actions/setup-chrome@v1` (`install-dependencies: true`) and
  `Run Blood WASM browser CDP E2E` runs `DUST_REQUIRE_BROWSER=1 node
  packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
  target/roms/homebrew_ds.nds` from `experiments/blood-dust` with
  `DUST_BROWSER_BIN` from the `chrome-path` output; workflow YAML/run blocks
  validated locally, Actions not executed locally. CI is Blood-only by default
  (frozen oracle in `ci_checks`, `bench_desktop_ui`, WASM E2E); legacy Rust
  toolchain/build/bench/parity steps are opt-in only via manual
  `workflow_dispatch` with `rust_parity=true`.

### Build and run `desktop_ui`

```bash
cd experiments/blood-dust

BLOOD_TOOLCHAIN=local blood build dust_desktop_ui.main --release --opt 3 --lto full \
  -o target/dust-desktop-ui

# Homebrew ROMs (generate if missing)
python3 tools/gen_homebrew_roms.py target/roms
./target/dust-desktop-ui --rom target/roms/homebrew_ds_3d.nds

# Headless / bench
./target/dust-desktop-ui --rom target/roms/homebrew_ds_3d.nds --headless --headless-frames 30
./target/dust-desktop-ui --rom target/roms/homebrew_ds_3d.nds --bench-frames 30 --no-audio
```

Other `desktop_ui` options: `--console auto|ds|3ds|switch`, `--config <path>`,
`--log <path>`, `--screenshot-dir <dir>`, `--diagnostics <path>`, `--no-gamepad`,
`--soak-seconds S` (positive integer <=86400; interactive loop for S seconds,
auto-exit, prints `DESKTOP_UI_SOAK`; rejects >max and combinations with
`--headless`/`--headless-frames`/`--bench-frames`).
The UI requires a display; use `xvfb-run -a` for windowed smoke tests.

### Checks, tests, gates, bench and packaging

```bash
cd experiments/blood-dust

# Workspace typecheck, lint and VM tests
blood check --all-errors
blood lint                          # full workspace exits 1: 232 pre-existing findings in legacy/untouched packages; touched/new migration packages: 0
blood test
blood check desktop_audio && blood test desktop_audio   # single package

# Standalone C shims/self-tests (also run by tools/ci_checks.sh)
bash packages/desktop_audio/build.sh
bash packages/desktop_gamepad/build.sh
bash packages/desktop_presence_ipc/build.sh
bash packages/desktop_control_client_ipc/build.sh

# Desktop UI parity, CI supplement, frozen oracle
tools/verify_desktop_ui.sh                  # 7/7: 5 homebrew DS + 3DS/Switch headless
tools/verify_desktop_ui.sh --skip-consoles  # 5/5 homebrew DS only
tools/verify_desktop_ui.sh --frames 60 --skip-build
tools/verify_oracle.sh --json               # frozen golden, never invokes Rust
tools/verify_oracle.sh --skip-build

# F4 web/Android offline verification
tools/verify_web.sh                         # WASM build + E2E + static + dev server + browser CDP E2E
tools/verify_android.sh                     # JNI stub + C ABI + Android static + build_apk.sh preflight
platform/android/build_apk.sh --help        # arm64 debug APK driver (--check prereq offline; --build/--out-dir)
platform/android/build_apk.sh --check       # hosts Linux x86_64/macOS (Windows rejected); exact release tokens Blood 0.0.26 + NDK API 28 + SDK android-35/build-tools 35.0.0 + JDK 17+ + Gradle 8.9+ (AGP 8.7.3), macOS JDK fallback; real APK not built here

# Full verification (Blood-only default: check + tests + frozen oracle + GPU C/integration + WASM E2E; 11 rows)
tools/verify_all.sh                         # --quick, --skip-wasm, --skip-oracle, --frames N
tools/verify_all.sh --skip-oracle
tools/verify_all.sh --rust-parity           # legacy opt-in: + Rust build/5-ROM parity (DUST_VERIFY_RUST=1)

# CI supplement: C ABI, oracle, C smokes (audio/gamepad/GPU/presence), web test_server, check_static, GDB/control + control CLI E2E, desktop_ui, packaging static+smoke
tools/ci_checks.sh
BLOOD_BIN=/path/to/blood tools/ci_checks.sh

# Static host checks, local web server, browser E2E, F5 Rust-migration audit
python3 packages/wasm/web/check_static.py
python3 packages/wasm/web/server.py          # --host 127.0.0.1 --port 8080
node packages/wasm/web/tests/test_browser.mjs  # raw-CDP Chromium E2E (positional [wasm] [rom] override DUST_WASM/DUST_ROM; DUST_BROWSER_BIN invalid exits 1; SKIP without browser unless DUST_REQUIRE_BROWSER=1)
python3 platform/android/check_static.py
tools/audit_rust_migration.sh               # --json, --help

# Bench, interactive smoke, soak, packaging
tools/bench_desktop_ui.sh --headless --frames 30 --skip-build
tools/smoke_desktop_ui_interactive.sh --skip-build --strict   # --console ds|3ds|switch or SMOKE_DESKTOP_UI_CONSOLE
tools/soak_desktop_ui.sh --headless --frames 120 --runs 2 --skip-build
tools/soak_desktop_ui.sh --soak-seconds 5 --skip-build
tools/package_desktop_ui.sh --version 0.1.0
tools/package_desktop_ui.sh --skip-build --version 0.1.0 --out-dir target/dist

# Legacy SDL2 / Rust comparison benches
./bench.sh --with-rust                      # opt-in (BENCH_WITH_RUST=1); --suite ds --runs 7 --skip-wasm, --rom ...
./bench_desktop.sh --rom-homebrew --frames 30 --runs 3   # Blood-only default; add --with-rust/BENCH_WITH_RUST=1
# --skip-rust-desktop is an alias for the Blood-only default in bench_desktop.sh
```

## Package index

Test status below only records whether tests are present; no test counts are
invented here.

### Core emulators and shared infrastructure

| Package | Name | Role | Deps / FFI | Key commands / tests | Status |
|---|---|---|---|---|---|
| `common` | `dust_common` | Shared `BenchResult`, FNV-1a, percentiles, console/Horizon helpers | none, `caps: []` | `blood test common`; `src/tests.blood` | Core shared |
| `ds` | `dust_ds` | Nintendo DS emulator core: ARM9/7, memory/VRAM, GPU2D/3D, SPU/audio, BIOS HLE, cartridge/SPI, savestates | `dust_common` | `blood test ds`; `src/tests.blood` + `*_tests.blood` (plus tests in `core`/`memory`/`spu`/`arm_cpu`) | Core, 5/5 homebrew parity |
| `ctr` | `dust_ctr` | Nintendo 3DS core: ARM11, DSP/audio, PICA shader, loader/kernel/services | `dust_common` | `blood test ctr`; `src/tests.blood` | Core |
| `nx` | `dust_nx` | Nintendo Switch core: ARM64, NCE table, Maxwell GPU, kernel/loader/services | `dust_common` | `blood test nx`; `src/tests.blood` | Core |
| `nx_jit` | `dust_nx_jit` | x64 JIT and AArch64 NCE runtime/bench | `dust_common`, `dust_nx`, `dust_sys_shim` (`allow_ffi`); FFI `mmap`/`munmap`/`mprotect`/`memcpy`/`__clear_cache`/pthread JIT symbols | `blood test nx_jit`; `src/tests.blood`; used by `bench-cli` | Core/experimental |
| `sys_shim` | `dust_sys_shim` | C shim for atomics, ucontext PC, NCE host entry | FFI `dust_atomic_*`, `dust_ucontext_*`, `dust_nce_*`; C `c/dust_shim.c` | `blood test sys_shim`; `src/tests.blood` | Core support |
| `cabi` | `dust_cabi` | C ABI for DS/3DS/Switch: core lifecycle, input, frame, layout, savestate, memory, battery, audio | deps `dust_common`/`dust_ds`/`dust_ctr`/`dust_nx`; FFI symbols `dust_core_*` | `test_cabi.c`; run via `tools/ci_checks.sh`; builds `libdust_blood_core.so` + `dust_core.h` | Shared ABI |
| `bench-cli` | `dust_bench_cli` | Unified bench/ROM CLI (`--verify`, `--suite`, `--rom`) and `print_bench` | deps `dust_common`/`dust_ds`/`dust_ctr`/`dust_nx`/`dust_nx_jit`; `ffi: Ffi {}` | `blood build dust_bench_cli.main --release ...`; no `tests.blood`; exercised by `bench.sh`/`verify_all.sh` | Tool |
| `wasm` | `dust_wasm` | WASM bundle (`dust_wasm_create/set_input/run_frame/reset/main_ram/save_state/load_state`, backup/save/60f exports) and static web shell/PWA assets under `web/` (`index.html`, `app.js`, `sw.js`, `manifest.webmanifest`, `dust_blood.wasm`) | deps `dust_common`/`dust_ds`/`dust_ctr`/`dust_nx`; FFI export symbols, `ld_flags: ["--export-memory"]` | `node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm`, `node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm`; `python3 packages/wasm/web/check_static.py`; `python3 packages/wasm/web/server.py`; `node packages/wasm/web/tests/test_browser.mjs` (raw-CDP Chromium E2E; reads `DevToolsActivePort` with stderr fallback, cleans up browser/server/temp on SIGINT/SIGTERM, asserts `dust-homebrew_ds-*` screenshot); no `tests.blood` | F4 web shell; CI builds with `--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`; Node E2E + static/server checks in CI; browser E2E runs in `verify_web.sh` locally (`SKIP` distinct from `OK` without Chromium unless `DUST_REQUIRE_BROWSER=1`; `--skip-build` respects `DUST_WASM`/`DUST_ROMS_DIR`, build mode uses freshly built target paths; ROM-generation failure prints `RESULT: FAIL`; verified Brave direct PASS, `--skip-build` PASS, browser-less PATH `SKIP` PASS, `DUST_REQUIRE_BROWSER=1` FAIL, custom paths PASS, forced ROM failure `RESULT: FAIL`, SIGTERM cleanup exit 143 no leftovers) and in CI after WASM Node E2E when Blood is available (`browser-actions/setup-chrome@v1` + `DUST_REQUIRE_BROWSER=1`; workflow YAML/run blocks validated locally, Actions not executed locally); browser E2E also stubs suspended `AudioContext`/`AudioWorkletNode` for bounded 250 ms initial resume, persistent gesture listeners (retry across gestures; removed on running/context replacement/`addModule` failure; actual add/remove), 500 ms pending timeout retry, rejection fallback, `addModule` failure close/reset/retry and overlapping ROM loads sharing one pending resume/timer, one `ctx.resume()` and one gesture fallback/cleanup; real PWA OS install/Firefox/Safari and real Safari/Firefox autoplay gesture behavior manual/unverified |
| `wasm-bench` | `dust_wasm_bench` | Pure WASM benchmark exports `bench_ds`/`bench_ctr`/`bench_nx` | deps `dust_ds`/`dust_ctr`/`dust_nx`; FFI export symbols | `node packages/wasm-bench/run_wasm.mjs`; no `tests.blood` | Tool |
| `desktop` | `dust_desktop` | Legacy SDL2 desktop frontend and benchmark fallback | deps `dust_common`/`dust_ds`; FFI `dust_sdl_*`, C `SDL2` (`c/sdl2_shim.c`) | `blood build dust_desktop.main`; `src/tests.blood`; `bench_desktop.sh` (Blood-only default; Rust comparison opt-in) | Legacy fallback until F5 |

### Desktop app, UI and host services (F0)

| Package | Name | Role | Deps / FFI | Key commands / tests | Status |
|---|---|---|---|---|---|
| `desktop_ui` | `dust_desktop_ui` | Blood-first desktop app entry (`dust_desktop_ui.main`): official `ui` scene/app, emulation thread, config/log/input/hub/saves/diagnostics/screenshots, native ROM/folder dialogs, optional Discord presence, interactive soak (`--soak-seconds`), DS full app + 3DS/Switch software modes | deps `dust_common`/`dust_ds`/`dust_ctr`/`dust_nx`, `desktop_console`/`desktop_console_ui`, `desktop_audio`, `desktop_gamepad`, `desktop_core`, `desktop_config`, `desktop_input`, `desktop_log`, `desktop_saves`, `desktop_png`, `desktop_hub`, `desktop_recents`, `desktop_debug`, `desktop_diagnostics`, `desktop_dialogs`, `desktop_presence`, `desktop_presence_ipc`, official `ui` (`allow_ffi`, live-relayout callback) and `ui.tokens` | `blood build dust_desktop_ui.main --release --opt 3 --lto full -o target/dust-desktop-ui`; `src/tests.blood` (123 test blocks); `tools/verify_desktop_ui.sh`, `bench_desktop_ui.sh`, `soak_desktop_ui.sh`, `smoke_desktop_ui_interactive.sh` | Active main app; ROM/folder dialogs wired (`desktop_dialogs`); optional Discord presence wired in DS and console-session loops (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`) with fake-transport tests only (real Discord untested); `desktop_cli`/`desktop_control`/`desktop_gdb` not wired; 3DS/Switch interactive sessions now have the Hub overlay (Hub/recents/Settings/Saves managed slots/Log/Firmware); Settings persists config and reopens audio at the console sample rate; managed saves save/load/delete generic slots via `CoreSession`+`desktop_saves` with `rom_hash` guard; console sessions seed the active ROM into recents (digest/console) so managed save slots infer the console for direct path launches; audio is paused while the Hub is open; Log text input is routed to the Log search without colliding with emulator hotkeys; Debug remains DS-only (`debug_supported=false` hides Debug and ignores `OpenDebug`), and `launch_supported=false` gates Launch actions (Launch button disabled, `Activate`/`LaunchRom` ignored, logged no-op in console sessions). Quick save/load F5/F9 uses generic slots via `CoreSession`+`desktop_saves` for DS/3DS/Switch (with preview), and console interactive logging/audio are wired: `desktop_audio` opens at the core sample rate (DS 32768, 3DS 32728, Switch 48000), applies DS DC/gain adjust only on DS, honors volume/mute/`audio.enabled`/`--no-audio`, queues `session.audio_samples` after each step, captures `audio_stats` before close only when diagnostics/soak metrics are on (`--diagnostics`/`--soak-seconds`; empty in normal interactive) and closes cleanly (`LogBuffer` with config/rom/window/`ui: exit` lines, `--log` flush, diagnostics log summary); console sessions load runtime config for startup/logging/diagnostics and keyboard input bindings (`input.keyboard`), while the console non-keyboard binding UI remains DS-only; interactive smoke PASS locally (Xvfb+xdotool), CI runs strict; interactive soak short 5 s Xvfb PASS + null-PCM 60 s PASS DS/3DS/Switch (0 underruns, latency 0 ms, wall p99 ~19–20 ms, input n=0), sustained 15–30 min/hardware p99 pending |
| `desktop_core` | `desktop_core` | Worker thread + triple buffer + raw `blood_ui_image` upload | deps `dust_common`/`dust_ds`; FFI `blood_ui_image`, `caps: [.Clock]`, `test_caps: [.Scheduler]` | `blood test desktop_core`; `src/tests.blood` (scheduler-gated stress tests; prior timing flake was test deadline, now resolved with a longer guard) | Wired in `desktop_ui` |
| `desktop_console` | `desktop_console` | Multi-console software headless session (DS/3DS/Switch), including per-console audio sample rate (32768/32728/48000) and deterministic ROM hash getters | deps `dust_common`/`dust_ds`/`dust_ctr`/`dust_nx` | `blood test desktop_console`; `src/tests.blood` | Used by `desktop_console_ui`/`desktop_ui` |
| `desktop_console_ui` | `desktop_console_ui` | Official-`ui` adapter for console sessions | deps `desktop_console`/`dust_common`, official `ui` (`allow_ffi`) and `ui.tokens` | `blood test desktop_console_ui`; `src/tests.blood` | Used by `desktop_ui` (3DS/Switch) |
| `desktop_audio` | `desktop_audio` | ALSA S16 stereo stream at the requested sample rate (32768 DS, 32728 3DS, 48000 Switch in `desktop_ui`; DS DC/gain adjust only on DS), ring/DRC, volume/mute/pause/fast-forward, sync pacing | FFI `desktop_audio_*`; Linux C `c/desktop_audio_alsa.c`, libs `asound`/`pthread`; macOS/Windows C `c/desktop_audio_null.c` (no libs) | `packages/desktop_audio/build.sh`; `blood test desktop_audio`; `src/tests.blood` + C smoke ALSA/PCM null (Linux) + `test_desktop_audio_null` | Wired in `desktop_ui` for DS and 3DS/Switch (interactive audio, stats captured with diagnostics/soak metrics, close); Linux interactive audio untested on real hardware; macOS/Windows null backend returns open error (UI muted, no sound until native CoreAudio/WASAPI) |
| `desktop_gamepad` | `desktop_gamepad` | Linux `evdev` gamepad polling/hotplug; null backend on macOS/Windows | deps `dust_common`; FFI `dust_gamepad_*`; Linux C `c/evdev_gamepad.c`, macOS/Windows C `c/gamepad_null.c` (open 0, no devices), C self-tests `c/test_gamepad.c` (Linux evdev) and `c/test_gamepad_null.c` | `blood test desktop_gamepad`; `src/tests.blood`; `packages/desktop_gamepad/build.sh` (Linux builds/runs `c/test_gamepad.c` + `c/test_gamepad_null.c`; non-Linux runs null test only; `build/` ignored via `.gitignore`; also run by `tools/ci_checks.sh`) | Wired in `desktop_ui`; C self-tests pass; physical gamepad untested; no gamepad on macOS/Windows until native backends |
| `desktop_input` | `desktop_input` | Input bindings/remap/chords/gamepad mapping/router | deps `dust_common` | `blood test desktop_input`; `src/tests.blood` | Wired in `desktop_ui`, including keyboard overrides from the loaded runtime config in DS and console sessions |

### Desktop services and tools (F0b–F2)

| Package | Name | Role | Deps / FFI | Key commands / tests | Status |
|---|---|---|---|---|---|
| `desktop_config` | `desktop_config` | Versioned JSON config, sections, overrides/clamping, XDG paths, backup recovery, per-game overrides | `caps: [.Fs]` | `blood test desktop_config`; `src/tests.blood` | Wired in `desktop_ui` for runtime config in DS and console sessions (startup/logging/diagnostics/keyboard bindings); Settings UI/hub works for all consoles and persists config/reopens audio at the console sample rate. Per-game override store/resolve APIs (`GameConfigKey`, `save/load/delete/list_game_overrides`, `resolve_config_for_game`) exist and are tested in `desktop_config`, but `desktop_ui`/`desktop_hub` do not call them and there is no UI wiring yet |
| `desktop_saves` | `desktop_saves` | Save slots quick/1..9 (`DSLS` v1/v2, DSSV v8), battery sidecar/autosave, compressed PNG previews v2; generic slots for DS/3DS/Switch via `desktop_ui` `CoreSession` | deps `dust_common`/`dust_ds`/`desktop_png`; `caps: [.Fs, .Env]` | `blood test desktop_saves`; `src/tests.blood` | Wired in `desktop_ui`: DS managed slots plus generic quick save/load F5/F9 and Hub managed slots via `CoreSession` for DS/3DS/Switch (with `rom_hash` guard) |
| `desktop_hub` | `desktop_hub` | Start Hub/Settings/Saves/Debug/Firmware/Log overlay UI (`HubApp`, reducer, a11y/snapshots), per-console recent metadata/digest/launch console, save-slot console resolution and preview labels, `save_generic_slot_with_preview`, `debug_supported`/`launch_supported` flags | deps `dust_common`/`desktop_debug`/`desktop_config`/`desktop_saves`/`desktop_recents`/`desktop_firmware`/`desktop_log`, official `ui`/`ui.tokens` | `blood test desktop_hub`; `src/tests.blood` (105 tests) | Wired for DS and 3DS/Switch (Debug hidden/ignored and Launch actions gated/disabled in console sessions via `debug_supported`/`launch_supported`: Launch button disabled, `Activate`/`LaunchRom` ignored; slots infer console from seeded recents); Log overlay synced to app `LogBuffer` via `sync_hub_log`; actions use a 2/3-column grid at 256x384/400x480 and a row at 1280x720 |
| `desktop_recents` | `desktop_recents` | ROM metadata parse, XDG recents persistence, directory scan/merge | deps `dust_common`/`dust_ds`; `caps: [.Fs]` | `blood test desktop_recents`; `src/tests.blood` | Wired |
| `desktop_firmware` | `desktop_firmware` | BIOS7/BIOS9/firmware discovery, validation, resolution and bounded loading | deps `dust_common`; `caps: [.Fs]` | `blood test desktop_firmware`; `src/tests.blood` | Wired discovery; core loader pending |
| `desktop_log` | `desktop_log` | Bounded log buffer, filters, rotating file sink, `LogViewer` model | `caps: [.Fs]` | `blood test desktop_log`; `src/tests.blood` | Wired in `desktop_ui` |
| `desktop_diagnostics` | `desktop_diagnostics` | Redacted diagnostics report (system/runtime/config/pacing/log), deterministic JSON/text, atomic write | `caps: [.Fs]` | `blood test desktop_diagnostics`; `src/tests.blood` | Wired via `desktop_ui --diagnostics` |
| `desktop_debug` | `desktop_debug` | ARM/Thumb disassembler, CPU/ROM/VRAM/audio snapshots, virtual hexdump, memory/register edit APIs | deps `dust_common`/`dust_ds` | `blood test desktop_debug`; `src/tests.blood` | Wired debug views/editing |
| `desktop_png` | `desktop_png` | Pure Blood PNG encoder/decoder (fixed-Huffman deflate + stored fallback) and framebuffer helpers | deps `dust_common` | `blood test desktop_png`; `src/tests.blood` | Wired for screenshots/previews |
| `desktop_dialogs` | `desktop_dialogs` | Native dialog builders/parsers (zenity/kdialog/osascript/PowerShell) + argv `ProcessRunner`/`FakeRunner` with timeout | `caps: [.Process, .Env, .Fs]` | `blood test desktop_dialogs`; `src/tests.blood` | Wired in `desktop_ui` for startup ROM dialog and Hub library folder picker; `host_env` falls back to `std.os.target` when `OS`/`OSTYPE` absent; macOS/Windows execution untested |
| `desktop_cli` | `desktop_cli` | Pure CLI/env model (`DUST_*`) and parser parity with `desktop_ui` | `caps: []` | `blood test desktop_cli`; `src/tests.blood` | Present, not wired (app uses own parser) |
| `desktop_presence` | `desktop_presence` | Pure Discord IPC framing, handshake/activity JSON, `UpdateGate` | `caps: []` | `blood test desktop_presence`; `src/tests.blood` | Used by `desktop_presence_ipc` and optional `desktop_ui` presence; untested with real Discord |
| `desktop_presence_ipc` | `desktop_presence_ipc` | Discord UDS socket shim + `Connection`/`PresenceService`/`PresenceRunner` retry/backoff | deps `desktop_presence`; FFI `desktop_presence_ipc_*`; Linux/macOS C `c/discord_ipc.c`, Windows C `c/discord_ipc_null.c` | `packages/desktop_presence_ipc/build.sh`; `blood test desktop_presence_ipc`; `src/tests.blood`; C: Linux runs UDS smoke `tests/test_discord_ipc.c` + `tests/test_discord_ipc_null.c`, non-Linux runs `tests/test_discord_ipc_null.c` only | Wired optionally in `desktop_ui` via `PresenceSession` for DS and console sessions (`--discord-client-id`/`DUST_DISCORD_CLIENT_ID`/`--no-presence`); fake-transport tests only; real Discord untested; Windows null backend has no Discord presence |
| `desktop_gdb` | `desktop_gdb` | GDB RSP server over TCP/stdio for DS: framing, target.xml, vCont, step/breakpoints, memory | deps `dust_common`/`dust_ds`; FFI `gdb_socket_*`; C `c/gdb_socket.c` | `blood test desktop_gdb`; `src/tests.blood`; `python3 packages/desktop_gdb/tests/smoke.py target/dust-desktop-gdb target/roms/homebrew_ds.nds` | Standalone tool; 15-compatible handshake |
| `desktop_control` | `dust_desktop_control` | Control daemon: JSON-RPC 2.0 stdio/UDS/MCP/HTTP+SSE, session/debug/memory/register/disasm/screenshot tools; HTTP body cap 16 MiB (413 early if `Content-Length` >16 MiB, declared length retained as sentinel), header cap 64 KiB (431 if header end >64 KiB, exact 65536/65537 tested), bounded early-response finish (`shutdown` write + drain declared body capped <= `MAX_HTTP_DRAIN_BYTES` (16 MiB+1), 250 ms timeout) so queued 413 survives, `LineFramer.take_final` strips trailing CR, `LineFramer` line cap `MAX_LINE_BYTES` 16 MiB (exact accepted; over-limit rejected with buffer cleared + `overflow` flag), bounded 4096 B stdio scratch (same as UDS) with over-limit JSON-RPC parse error `-32700` and clean stdio exit/connection close (stdio process exits 0; UDS daemon keeps serving later connections); on UDS, after the `-32700` reply `dust_uds_finish` does `shutdown(SHUT_WR)` + bounded drain/discard (newline/EOF/16 MiB/250 ms monotonic deadline) before `uds_close` so the peer gets the response/EOF without `ECONNRESET`, smoke loops 20 overflow connections + a stalled no-newline connection with bounded timeout (10/10 runs zero resets; shortcut: streaming beyond cap/timeout can still reset), `MAX_STATE_BYTES` 544 MiB; pathless DS `save_state` (~10 MB base64) still supported, HTTP smoke covers pathless `save_state`/`load_state` inline (~10 MB base64) and full 16 MiB+1 body 413 with daemon health | deps `dust_common`/`dust_ds`/`desktop_debug`/`desktop_png`; `caps: [.Fs, .Stdio, .Env]`; FFI `dust_uds_*`/`dust_http_*`; C `c/uds_server.c`, `c/http_server.c` | `blood test desktop_control`; `src/tests.blood`; `python3 packages/desktop_control/tests/smoke.py <daemon-bin> <rom.nds>` | Standalone daemon; not wired into app |
| `desktop_control_client` | `desktop_control_client` | Pure JSON-RPC, MCP, HTTP/SSE request builders and response parsers (16 MiB response caps) | deps `dust_common` | `blood test desktop_control_client`; `src/tests.blood` | Used by control CLI/IPC |
| `desktop_control_client_ipc` | `desktop_control_client_ipc` | C11 UDS/TCP socket shim + `ControlTransport`/`HostTransport` adapters; default timeout 30 s; on send `ERR_SOCKET`/`ERR_CLOSED`, `http_exchange` attempts one `recv_http` to surface a queued 413 (falls back to original send error) | deps `desktop_control_client`; FFI `control_socket_*`; C `c/control_socket.c` | `packages/desktop_control_client_ipc/build.sh`; `blood test desktop_control_client_ipc`; `src/tests.blood` + `tests/test_control_socket.c` | Present; real daemon E2E exercised via `desktop_control_cli/tests/smoke.py` in `tools/ci_checks.sh` |
| `desktop_control_cli` | `desktop_control_cli` | One-shot control CLI over UDS/HTTP with JSON output | deps `dust_common`/`desktop_control_client`/`desktop_control_client_ipc`; `caps: [.Stdio, .Env]` | `blood test desktop_control_cli`; `src/tests.blood`; `python3 packages/desktop_control_cli/tests/smoke.py <cli-bin> <daemon-bin> <rom.nds>` | Present; real daemon E2E smoke run by `tools/ci_checks.sh` |

### GPU integration (F3)

| Package | Name | Role | Deps / FFI | Key commands / tests | Status |
|---|---|---|---|---|---|
| `desktop_gpu` | `dust_desktop_gpu` | Standalone C11 `wgpu-native` v29 headless 2D/3D renderer prototypes (tiles/BG/OBJ/3D/scene/blend/mosaic/brightness/present) | FFI declarations `dust_gpu_*` plus host shim `dust_gpu_host_create/destroy/present_rgba_u32/last_error`; Blood wrappers with pure source-slice guard; no C link in `package.blood`; C `c/dust_gpu.c` built separately against `wgpu-native` v29; host bridge `c/dust_gpu_host.c`/`c/dust_gpu_host.h` | `packages/desktop_gpu/build.sh`; `blood test desktop_gpu` (1 VM test); C `c/test_dust_gpu.c` (310 core pixel-diff CPU checks); 49 host checks (30 positive + 19 rejection) via sibling `desktop_gpu_integration` | Standalone, not linked into `desktop_ui` |
| `desktop_gpu_integration` | *(no `package.blood`)* | Headless C gate: real DS frames via C ABI presented through `desktop_gpu` (5 homebrew ROMs, rotations/scales/formats/letterbox) | C `tests/test_gpu_integration.c`; `build.sh`; depends on `cabi`, `desktop_gpu`, `wgpu-native` v29 | `packages/desktop_gpu_integration/build.sh`; run by `tools/ci_checks.sh` when wgpu-native available | Standalone C harness; not a Blood package |

### Web and Android (F4)

| Package | Name | Role | Deps / FFI | Key commands / tests | Status |
|---|---|---|---|---|---|
| `desktop_web` | `dust_desktop_web` | Pure host-contract probe for web shell: state machine, input mapping/gamepad/touch, savestate/backup ABI flows, 17-byte input packet | deps `dust_common`; `caps: []`, no FFI | `blood check desktop_web && blood test desktop_web`; `src/tests.blood` | Contract/reference only; not a live host (web shell lives in `packages/wasm/web`) |
| `android_jni` | *(no `package.blood`)* | Thin JNI/Kotlin bridge over Dust C ABI (`kotlin/NativeCore.kt`, `c/dust_jni.c`, `c/dust_jni.h`) + host stub smoke; Android host skeleton under `platform/android/` with APK driver `build_apk.sh` (`--check` offline prereq/version validation on Linux x86_64/macOS, Windows rejected cleanly: exact release tokens Blood 0.0.26, JDK 17+ and Gradle 8.9+ for AGP 8.7.3 rejecting prerelease/suffix; NDK API 28, SDK `android-35`/`build-tools/35.0.0`; JDK from canonicalized `JAVA_HOME`, macOS `/usr/libexec/java_home -v 17+`, or marker-checked `javac` root rejecting `/usr`; Gradle probed with selected JDK env; PATH tools canonicalized absolute; `--build` arm64 cdylib + NDK JNI with `-Wl,--no-undefined -Wl,-z,max-page-size=16384`—core `.so` 16 KB alignment depends on Blood linker—+ Gradle `:app:assembleDebug`, `--out-dir`, build may need network; `.gitignore` covers `app/build/`, `jniLibs`, `.gradle`, `local.properties`) | C/Kotlin files; no Blood manifest; links `libdust_blood_core.so` from `cabi` | `packages/android_jni/build_test.sh`; `tests/test_jni_stub.c`; `python3 platform/android/check_static.py`; `platform/android/build_apk.sh --check`; `build_test.sh` and `check_static.py` run by `tools/ci_checks.sh`; `tools/verify_android.sh` validates `build_apk.sh` syntax/`--help`/`--check` (SKIPs `--check` cleanly when Android prerequisites are missing) | Host stub + static checks OK; `--check`/`--build --out-dir` synthetic fixtures `READY`/negative versions and `tools/verify_android.sh` PASS; real arm64/APK on-device build not verified (missing NDK/JDK/SDK/Gradle) |

## Licenses and third-party notices

See `experiments/blood-dust/packages/THIRD-PARTY-NOTICES.md` for the full
summary (exact versions and license texts are not duplicated here). In short:
Dust is GPL-3.0; no Switchblade code is copied or vendored; Blood `0.0.26` and
the official Blood packages are MIT and not vendored (`package.lock` pins them);
`wgpu-native` v29 is an external Linux-host dependency (not bundled, not used
by macOS/Windows hosts); other runtime/build dependencies come from the host
platform and remain under their own licenses, with per-platform notes under
`experiments/blood-dust/platform/*/THIRD-PARTY-NOTICES.md`.

## Known inconsistencies / notes

- Source `test` block counts verified at this update: `ds` **176**, `desktop_ui` **123**,
  `desktop_hub` **105**, `desktop_core` **11**, `desktop_config` **32**, `desktop_cli` **37**,
  `desktop_saves` **37**, `desktop_console` **13**, `desktop_log` **23**, `desktop_gpu` **1**,
  `desktop_debug` **36**, `desktop_presence` **15**, `desktop_presence_ipc` **18**,
  `desktop_dialogs` **24**, `desktop_control` **51**, `desktop_control_client_ipc` **11**.
  Workspace sources contain **938** `test` blocks, and the complete verified `blood test` run
  passed **938/938 tests** (listed/picked=938, executed=610, cached=328, `failed=0`, `skipped=0`,
  `refused=0`);
  `blood check --all-errors` OK, `blood lint` 0 findings in touched/new migration packages
  (`desktop_*`, `wasm`, `android`/`platform`); full workspace has 232 pre-existing findings in
  legacy/untouched packages (`ds` 162, `ctr` 28, `nx` 26, legacy `desktop` 13, `bench-cli` 1,
  `common` 1, `nx_jit` 1)).
  Treat counts as snapshots; the workspace total varies with concurrent work.
- Linux packaging final full-build validation: tarball ~1.6 MB with complete contents
  (`bin/dust-desktop-ui`, `.desktop`, SVG icon, README, LICENSE, THIRD-PARTY-NOTICES, `install.sh`);
  extracted smokes 7/7 (5 DS 30f + 3DS/Switch 5f), `--diagnostics`, `desktop-file-validate`,
  `install.sh --prefix ... --destdir`, and `ldd` with no `not found`. `libwgpu_native.so` remains
  an external dependency (not bundled) and the build-machine `RUNPATH` risk is documented in
  `platform/linux/README.md`; modes are normalized (dirs `755`, bin/install `755`,
  docs/`.desktop`/SVG `644`), and `tools/verify_packaging_repro.sh` passes locally comparing two
  builds (umask 002/022, fixed `SOURCE_DATE_EPOCH`) that require identical SHA-256 and bytes;
  the hash varies with the binary/epoch and is a validation snapshot, not a fixed contract.
  `tools/ci_checks.sh` keeps the
  shorter tarball + extracted 3D hash smoke. Offline F4 tools: `tools/verify_web.sh`
  (includes raw-CDP Chromium browser E2E when a browser is available; browser stage
  reports `SKIP` distinctly, `--skip-build` respects `DUST_WASM`/`DUST_ROMS_DIR`,
  ROM-generation failure prints `RESULT: FAIL`; CI runs the browser CDP E2E after
  WASM Node E2E when Blood is available with `browser-actions/setup-chrome@v1` and
  `DUST_REQUIRE_BROWSER=1`; workflow YAML/run blocks validated locally, Actions not
  executed locally),
  `tools/verify_android.sh` (no SDK/NDK/Gradle/APK/device build) and
  `platform/android/build_apk.sh --check` (prereq/version validation only on Linux x86_64/macOS
  with Windows rejected cleanly, strict release tokens, macOS JDK fallback; `MISSING_PREREQUISITES`
  clean; synthetic `READY`/negative version fixtures and `--build --out-dir` flow verified; real
  APK not built here).
- Portable null backends exist so macOS/Windows can compile/check the packages:
  `desktop_audio` links `c/desktop_audio_null.c` (open returns error, UI stays muted),
  `desktop_gamepad` links `c/gamepad_null.c` (open 0, no devices), and
  `desktop_presence_ipc` links `c/discord_ipc.c` on Linux/macOS and
  `c/discord_ipc_null.c` on Windows; `desktop_dialogs` uses `std.os.target`
  when `OS`/`OSTYPE` are absent. These stubs mean no sound/gamepad (or
  Windows Discord presence) until native backends land; real macOS/Windows
  compilation and runtime are still unverified (only Linux checks were run:
  package checks/tests, lint, C syntax/symbols and Linux smokes).
- Presence is wired optionally in `desktop_ui` (interactive DS loop and console-session loop
  both drive `PresenceSession`; fake-transport tests cover start/tick/pause/stop/errors, and
  `--discord-client-id`/`--no-presence`/`DUST_DISCORD_CLIENT_ID` parse), but real Discord
  end-to-end behavior is unverified. `desktop_cli`, `desktop_control*`, and `desktop_gdb` remain
  standalone/not wired into the app; `desktop_hub`'s Log overlay is synced to the app
  `LogBuffer`, and incomplete app hotkeys remain a known gap.
- `tools/smoke_desktop_ui_interactive.sh` passed locally with the current release binary and
  Xvfb+xdotool for DS/3DS/Switch (`--console ds|3ds|switch` or `SMOKE_DESKTOP_UI_CONSOLE`, default
  `ds`; per-console window title/ROM/diagnostics, non-DS log assertions limited to common events;
  window mapped, F5, F9, F12 PNG 256x384 393698 bytes on DS, F2 hub open/close, Escape, clean
  exit, log, diagnostics JSON); with presence disabled, `strace` showed no Discord
  `socket`/`connect` calls. CI installs `xdotool` and runs it in strict mode with
  `--skip-build --strict` after the headless smoke (DS default). `tools/verify_desktop_ui.sh` passes 7/7 by
  default (5 DS 30f + 3DS/Switch 5f headless; 3D `fb_hash=0xbc52c854787b4034`) and 5/5 with
  `--skip-consoles`.
- Interactive soak `--soak-seconds` (positive integer <=86400) is implemented in `desktop_ui` and
  `soak_desktop_ui.sh` (actual frame periods, absolute-deadline pacing, auto-exit cleanup,
  `DESKTOP_UI_SOAK` line with `input_to_present_samples/p50_ns/p99_ns` before `audio_stats` and
  `SOAK_SAMPLE_CAP` 262144, proxy input-to-present from input `t_ns` to host clock after present;
  diagnostics JSON exposes `pacing.input_to_present_samples/p50_ns/p99_ns`; harness unsets
  `DUST_DISCORD_CLIENT_ID`, passes `--no-presence`, isolates `HOME`/`XDG_CONFIG_HOME`/cwd per run
  without clearing inherited `XDG_DATA_HOME`/`XDG_STATE_HOME`, and does not isolate or copy the
  battery sidecar `<rom>.sav` beside the ROM (a battery-backed ROM can read/write it across runs),
  validates `SOAK_DESKTOP_UI_TIMEOUT` as a positive integer with default timeout S+60 s, parses the
  line and fails if frames<=0, duration is unreasonable (`<` 95 % or S−1 s, whichever is larger, or
  `>` min(S+5 s, timeout)), `target_interval_ns<=0`, or `input_to_present_*` is partially present/non-numeric
  (accepts all three or none), parses `audio_stats` field by field (`frames=N/M`, non-negative
  integers for `underruns`/`overflows`/`dropped`/`latency_ms`/`rate`, signed integers for
  `volume_milli`/`drift_ppm`, flags 0/1; unknown/malformed fields fail with detail; empty is valid only without audio
  gates), applies audio gates `--require-audio`/`--max-audio-underruns N`/`--max-audio-latency-ms MS`
  (integer, uses `latency_ms`; all require `--soak-seconds`, reject `--no-audio`, and fail if
  `audio_stats` is empty —audio not enabled/opened—; `--require-audio` does not require `frames>0`
  because queued depth is instantaneous, not cumulative; bench/headless rejects audio gates; no
  `--min-audio-frames`), and validates/applies `--max-p99-ms` (wall p99, in both bench and
  soak), `--max-input-p99-ms` (requires `--soak-seconds`, rejected in bench/headless mode; fails
  if input p99 is missing or exceeds), and `--min-cadence-pct` as non-negative non-empty numbers;
  harness help updated; the Markdown table adds `input->present n` and `p50/p99 ms` columns). The
  cap is a prefix (~72.8 min at 60 Hz, ~18.2 min at 240 Hz): while `--soak-seconds` accepts up to
  86400 (24 h), beyond the cap `frames`, wall totals, `wall_ms_per_frame`, `fps_mean`,
  `on_target_frames`, `dropped_frames`, and `cadence_pct` still cover the full run, while
  percentiles (wall/present/input-to-present p50/p99 and derived `fps_p50`/`fps_p99`) and the
  `input_to_present_samples` vector/count (`input->present n` table column and diagnostics field)
  cover only the prefix; no warning is emitted above the cap. Use <= ~1 h at 60 Hz for a valid p99. A direct
  5 s run under Xvfb passed (~5001 ms, cadence ~86 % on Xvfb; release 7/7 hashes unchanged, 3D
  `bc52c854...`); a real 60 s null-PCM soak (`DESKTOP_AUDIO_PCM=null`) passed on DS/3DS/Switch with
  `--require-audio --max-audio-underruns 0 --max-audio-latency-ms 50` (`audio_stats`: rates/rings
  DS 32768/4096, 3DS 32728/4091, Switch 48000/6000; 0 underruns, latency 0 ms, wall p99 ~19–20 ms,
  `input->present n`=0 without input; console sessions had `audio.enabled=true`; the earlier 1 s
  run passed with `frames=0/4096`, latency <=50 ms); the proxy fields were also verified with tests
  and a short xdotool soak. Sustained 15–30 min/hardware p99 at 59.8261 Hz is still pending with no
  long-run result yet; bench mode via `--bench-frames` remains unpaced.
- `experiments/blood-dust/README.md` keeps dated historical sections (2026-12-27/2026-12-28)
  mentioning `0.0.23`/`208` tests/`--opt z` (explicitly marked historical), while the current
  workspace is Blood `0.0.26` and current docs mention `--opt 3 --lto full`.
- `android_jni` and `desktop_gpu_integration` are under `packages/*` and match
  `workspace.blood`'s `members: ["packages/*"]`, but have no `package.blood`; they are
  invoked only through their own shell scripts/harnesses.
- `desktop_gpu` declares base (`dust_gpu_*`) and host-shim (`dust_gpu_host_*`) FFI symbols in
  `package.blood`, with Blood wrappers including the pure `host_src_slice_covers` guard (1 VM test),
  but cannot link its C library from the manifest (paths outside the package are rejected), so
  `build.sh` links it separately and `desktop_ui` does not use it yet; the C host bridge
  `c/dust_gpu_host.c`/`c/dust_gpu_host.h` is exercised by the sibling `desktop_gpu_integration`
  harness (49 host checks: 30 positive + 19 rejection), while `desktop_gpu`'s C suite covers 310
  core checks.
- `desktop_cli`, `desktop_control*`, and `desktop_gdb` are implemented/tested but not
  wired into the main `desktop_ui` app; several app hotkeys remain no-ops. `desktop_dialogs`
  and optional Discord presence are wired into `desktop_ui`.
