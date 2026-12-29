# Blood F4 Plan: Web and Android Hosts for Dust

Status: F4 spikes implemented in packages, no production host changes to
`frontend/web`/`frontend/android`. Shipped in the Blood workspace: zero-import
WASM core with savestate and DS battery (import/export) ABI, JS web shell with
gamepad/touch controls, drag-drop ROM/`.dstate`/`.sav`, battery and screenshot
controls, savestate/live-region checks, `server.py` local dev server and
installable PWA/offline shell (`manifest.webmanifest`, `sw.js` cache
`dust-blood-v6`, SVG icon, Install App/Update & Reload prompt buttons), pure
`desktop_web` contract (19 tests),
`android_jni` C/Kotlin bridge (host stub tests OK), and a classic-Views
`platform/android` host skeleton (SurfaceView touch/keyboard/gamepad, emu
thread, `AudioTrack`, `Shot` PNG screenshots, classic resources/theme/adaptive
icons, app-private savestate/battery persistence). Static checks cover Android
(12 groups, including resources/icons, persistence and screenshots) and the web
shell (11 groups, cache v6 and install/update wiring). Offline verification tools:
`tools/verify_web.sh` (WASM build + Node E2E + static checks + dev server tests +
raw-CDP Chromium browser E2E, skipped if no Chromium unless `DUST_REQUIRE_BROWSER=1`)
and `tools/verify_android.sh` (JNI host stub + C ABI artifacts + Android static
checks + `build_apk.sh` syntax/`--help`/`--check` preflight, `--check` `SKIP`
when SDK/NDK/JDK/Gradle are missing). CI runs the browser CDP E2E after the WASM Node E2E
when Blood is available (`browser-actions/setup-chrome@v1` with
`install-dependencies: true`, then `DUST_REQUIRE_BROWSER=1 node
packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
target/roms/homebrew_ds.nds` from `experiments/blood-dust`, with
`DUST_BROWSER_BIN` from the `chrome-path` output); workflow YAML/run blocks were
validated locally, Actions were not executed locally. `platform/android/build_apk.sh` drives the arm64
debug APK: `--help`, strict argument parsing, and `--check` offline prerequisite
validation (supported hosts Linux x86_64/macOS arm64/x86_64, Windows rejected
cleanly at preflight; exact release tokens only for Blood 0.0.26 even with
`BLOOD_TOOLCHAIN=local`, Gradle 8.9+ for AGP 8.7.3 and JDK 17+, rejecting
prerelease/suffix; NDK API 28 LLVM with portable version-sorted
`<sdk>/ndk/<latest>` selection, exact SDK `platforms/android-35/android.jar`
and `build-tools/35.0.0/aapt2`; JDK from canonicalized `JAVA_HOME`, macOS
`/usr/libexec/java_home -v 17+`, or marker-checked `javac` root rejecting
`/usr`; Gradle probed with the selected JDK env; PATH tools canonicalized
absolute). Default/`--build` builds
`dust_cabi` arm64 cdylib into `jniLibs/arm64-v8a`, compiles `dust_jni.c` with
NDK clang (JNI link flags `-Wl,--no-undefined -Wl,-z,max-page-size=16384`; core
`.so` 16 KB alignment still depends on the Blood linker), and runs Gradle
`:app:assembleDebug` (optional `--out-dir`); build mode may need network access
for Gradle plugins/dependencies. Platform `platform/android/.gitignore` covers
`app/build/`, `app/src/main/jniLibs/`, `.gradle/` and `local.properties`.
Preflight reports `MISSING_PREREQUISITES` cleanly and creates target/`jniLibs`
only after it passes; synthetic `READY`, fake `--build --out-dir` and negative
version fixtures were verified and `tools/verify_android.sh` passes, but a real
APK was not built here (missing NDK/JDK/SDK/Gradle) and on-device run is
unverified. Scope is Dust's Blood DS/3DS/Switch cores on the web (WASM)
and Android (arm64). External reference checkout studied (outside this repo;
not vendored or linked): `/tmp/opencode/switchblade` (`tools/web`,
`scripts/web-host.sh`, `site/assets/app`). Package index:
`experiments/blood-dust/packages/README.md`.

## 1. What Switchblade's web host actually does

| Piece | Path | Finding |
| --- | --- | --- |
| Build | `/tmp/opencode/switchblade/tools/web/build.sh` | Sources `scripts/toolchain.sh` (pins Blood `0.0.26` + sealed std-store) and `scripts/web-host.sh`; stages all `src/` + `libs/*` into a temp workspace and calls `build_web_host` -> `blood build site_web --cdylib --target wasm32-unknown-unknown --opt z --lto full -o site/assets/app/switchblade.wasm`; copies `libs/gui2/linux/shaders.wgsl` and `tools/web/panel.wgsl`. Output is committed. (External reference snapshot only; Dust's own `dust_wasm` build uses `--opt 3 --lto full`.) |
| Package | `/tmp/opencode/switchblade/tools/web/package.blood` | `site_web` depends on `ui`, `switchblade`, `switchblade_host`, `plugin.host`, and imports host functions (`measure_text`, `clock_now/wall/zone`, `random_fill`, `poll_events`, `present_frame`, `emit`, `copy_requested`, `panel_height`, `take_request`) via `Ffi.symbols` + `--allow-undefined --export-memory`. This is **not** zero-import. |
| App loop | `/tmp/opencode/switchblade/tools/web/main.blood` | Compiles the real desktop launcher loop into WASM over demo layers (`PageSystem`, `PageApp`, `PageClipboard`, `PageControl`, `PageMachine`). `step` drains input/timers, diffs state, emits page messages (open/copy/toast/state/secret/paste), and presents a display list only for the last frame in a batch. `Browser` extern service is the entire host API. |
| JS bindings | `/tmp/opencode/switchblade/site/assets/app/session.js` | Binds `env` imports; reads module memory fresh per call (never retains typed arrays after heap growth); queues `HostEvent` records (24 bytes); decodes frame buffers (quad 80 B, stroke 64 B, clip 32 B, run 64 B, icon 48 B); handles copy flag and control JSON requests. |
| Painting | `/tmp/opencode/switchblade/site/assets/app/paint.js`, `live.js`, `icons.js`, `windows.js`, `motion.js`, `dax.js`, `head.js`, `storage.js` | WebGPU draws the desktop's own WGSL shapes; Canvas2D draws text/icons; HTML `frost` divs and app windows are page-owned. Without WebGPU the live launcher is not painted (`launcher.js` falls back to committed stills + `storage.js`). Accessibility uses a hidden HTML input + `role=status` live region because canvas has no accessibility tree. |
| Headless check | `/tmp/opencode/switchblade/tools/web/check.mjs` | `bun tools/web/check.mjs` drives the built WASM through `session.js` in Node with fake clock/wall/zone/measure, asserts zero unbound imports, frame content/state/mode, click/keyboard behavior, clipboard success/denial, random failure, reduced motion, accessibility announcements, long random input wander, and window physics. No browser needed. |

Reusable architectural patterns (Switchblade is reference/inspiration only; no code is copied, vendored or linked):

1. **Host boundary is explicit and small.** One `Browser` service with FFI
   symbols, display-list arrays copied only for the presented frame, and
   separate structured `emit` messages for page actions.
2. **Test the built WASM headlessly.** A deterministic Node driver with fake
   time/measurement and DOM stubs catches frame/input/clipboard/accessibility
   regressions before a browser run.
3. **Do not cache WASM memory views across calls.** Heap growth detaches them.
4. **Page owns only host concerns** (canvas, audio, clipboard permission,
   file picker, windows/ARIA); state and layout belong in Blood.

What does **not** transfer directly:

- Switchblade `site_web` needs the full desktop app packages and uses Blood
  `0.0.26`; Dust's workspace now pins `0.0.26` too.
- Switchblade is an external architectural reference only; no Switchblade code
  is vendored or linked in this repo. Its native host links (`mac/*`,
  `gui2/linux`, `win/*`) have no web host or WebGPU renderer Dust can compile to
  WASM as-is, and Dust's `desktop_ui` UI stack uses the official first-party
  Blood `ui` package (`packages/desktop_ui/src/{logic,main}.blood` plus `ui`),
  which is native/host-oriented rather than a WASM target yet (the Linux host is
  the official Blood `ui` Linux host).
- Switchblade's WebGPU path has no live JS fallback for shapes, and its host
  imports require custom JS glue (`--allow-undefined`), unlike Dust's current
  zero-import WASM that runs from a plain static server.

## 2. Dust baseline

- **Web core**: `experiments/blood-dust/packages/wasm` (`dust_wasm`) builds
  `target/dust_blood.wasm` with `caps: []`, zero host imports, exports
  `dust_wasm_create/destroy/set_input/run_frame/reset/main_ram`,
  `dust_wasm_save_state/load_state` (two-phase, same ABI as `cabi`),
  `dust_wasm_set_backup/backup_kind/battery_size/battery_read/battery_write`
  (DS battery), and `ds/ctr/nx_wasm_60f`.
- **Web shell**: `experiments/blood-dust/packages/wasm/web/`
  (`index.html`, `app.js`, `audio-worklet.js`, `manifest.webmanifest`, `sw.js`,
  `icons/icon.svg`, `server.py`, `check_static.py`) is the minimal host:
  vanilla ES modules, no COOP/COEP, WebGL2 RGBA blit with Canvas2D fallback,
  `AudioWorklet` ring/resampler (`audioCtx.resume()` bounded by a 250 ms race
  whose timer is cleared in `finally` so autoplay-pending does not hang ROM
  loading; if still suspended after the race, persistent context-scoped
  `pointerdown`/`keydown`/`touchstart` gesture listeners retry resume across
  gestures with a 500 ms bounded wait and attempt tokens so a pending promise cannot wedge
  later gestures, resume is deduplicated per context, timers are cleaned up,
  repeated ROM loads do not re-arm, and gesture listeners are removed only
  when the context reaches running, is replaced, or `addModule`/worklet
  creation fails (core reset/`freeCore` preserves the audio context and
  pending gesture listeners for replay); if `addModule`/worklet creation
  fails, `audioCtx`/`audioNode` reset and the failed context closes for retry),
  keyboard + gamepad (deadzone, DS left-stick
  D-pad) + mouse/touch + on-screen touch controls on coarse/narrow viewports,
  console picker, `role="status"` live region, Save/Load State UI
  (feature-detected, two-phase, cleared on new ROM), **drag & drop** (one ROM
  `.nds`/`.3dsx`/`.nro`, `.dstate` state, or `.sav` battery; size/type/empty
  validation with overlay), **Screenshot** button (canvas PNG via `toBlob`
  with `toDataURL` fallback; `preserveDrawingBuffer: true`), DS battery controls
  (type selector, `.sav` import/download/clear), fixed 60 Hz pacing capped at
  3 frames/rAF, and **installable PWA / offline cache** (`manifest.webmanifest`
  standalone + SVG icon; `sw.js` cache-first precache of shell assets +
  `dust_blood.wasm`, cache `dust-blood-v6`, install/activate cleanup,
  `SKIP_WAITING`, network fallback / offline `index.html`; `Install App` shows on
  `beforeinstallprompt` and hides after `prompt()`/`userChoice` or
  `appinstalled`, while `Update & Reload` appears when a new worker reaches
  `installed` under an existing controller and posts `SKIP_WAITING`;
  `controllerchange` reloads once only for updates). `server.py` is the stdlib
  local dev server (correct WASM/PWA MIME types, `Cache-Control: no-store`,
  `nosniff`, no COOP/COEP) and `check_static.py` validates 11 static groups
  (files, manifest, index refs, controls incl. Install/Update, cache
  version/precache/lifecycle, app wiring incl. PWA registration/update message,
  forbidden patterns, README sync, JS syntax). Covered headlessly by
  `run_e2e_wasm_rom.mjs` (`SHELL_E2E`, `SHELL_STATE_E2E`) including on-screen
  touch input, pause/reset, savestate replay, battery UI, drag-drop, screenshot
  capture and PWA install/update prompt flows. The raw-CDP browser E2E
  (`packages/wasm/web/tests/test_browser.mjs`, Node 22 zero-dependency, Brave/
  Chrome/Chromium via `DUST_BROWSER_BIN` or PATH) runs an isolated temp shell/
  server/profile and verifies registration, cache and all precached assets,
  manifest/installability, offline reload after stopping the server, ROM load
  via `DataTransfer`, frame advance, save/load, PNG screenshot download
  (asserting `dust-homebrew_ds-*` filename), uncaught exceptions, and a stubbed
  suspended `AudioContext`/`AudioWorkletNode` flow asserting bounded 250 ms
  initial resume, no re-arm on repeated ROM loads, actual gesture listener
  add/remove, 500 ms pending timeout retry, rejection fallback, and `addModule`
  failure close/reset/retry; reads the CDP endpoint from `DevToolsActivePort`
  with stderr fallback and cleans up browser/server/temp on SIGINT/SIGTERM
  (exit 130/143). Real PWA OS install, Firefox, and Safari remain
  manual/unverified, including real Safari/Firefox autoplay gesture behavior.
- **Pure contract**: `experiments/blood-dust/packages/desktop_web` (19 tests,
  `caps: []`) models `ShellState`/`ShellEvent`, `WebController`, keyboard/
  gamepad/touch mapping, two-phase savestate ABI helpers and the 17-byte input
  packet; it is the seed for JS/Android host delegation.
- **C ABI**: `experiments/blood-dust/packages/cabi` (`libdust_blood_core.so`,
  header `target/dust_core.h`) exposes create/destroy, set_input, run_frame
  (pixels + i16 audio), GPU command stream, reset, save/load state, read/write
  memory, `dust_core_screen_layout`, DS battery (`set_backup`,
  `battery_size/read/write`, reset/savestate persistence) and per-core audio
  helpers (`audio_sample_rate/channels/sample_count`, `read_audio`); no
  console-detect-from-fd helper yet.
- **Android UI/core split**: existing `frontend/android/...` (Compose UI over
  `SurfaceView`, Rust `libdust_android.so`) is untouched. New Blood-path pieces:
  `experiments/blood-dust/packages/android_jni` (thin JNI C11 shim +
  `kotlin/NativeCore.kt`, host x86_64 stub tests against the real C ABI .so) and
  `experiments/blood-dust/platform/android` (Gradle classic-Views skeleton:
  `MainActivity`, `EmulatorHost` with dedicated emu thread, `lockCanvas` blit,
  `AudioTrack` ring, touch/keyboard/gamepad input with 12-bit bottom-screen
  touch, status overlay, `Shot` button/PNG screenshots under
  `filesDir/screenshots`, classic framework resources/theme/adaptive launcher
  icons, volume-key quick save/load and app-private persistence of savestates
  `filesDir/states/*.state` plus battery `<rom>.sav` autosave/flush;
  `check_static.py` validates 12 static groups in CI (including Android
  resources/icons, app-private persistence and screenshots); `build_apk.sh`
  is the arm64 debug APK driver (`--check` prereq/version validation on
  Linux x86_64/macOS with Windows rejected cleanly, `--build`/`--out-dir`, no
  real APK built here); still no on-screen
  controller/HUD/file picker/full save-slot UI).
- **Android ABI gaps**:
  - `frontend/android/rust/build_blood_android.sh` builds `packages/cabi` with
    `--target android-arm64 --emit cdylib` and requires NDK API 28
    (`aarch64-linux-android28-clang`). App defaults are `minSdk = 26` and
    `abiFilters = arm64-v8a, x86_64`; Blood `0.0.26` supports only
    `android-arm64` cdylib (`x86_64`/`armeabi-v7a` and Android `staticlib` are
    unsupported).
  - `build_blood_android.sh --check` currently reports
    `STATUS: MISSING_NDK_SYSROOT` in this environment (no `ANDROID_NDK_HOME`),
    so the actual arm64 link is not yet verified here.
  - `NativeCore.kt`'s `DsKey` bits are DS register order (`SELECT=1<<2`,
    `START=1<<3`, `RIGHT=1<<4`, ... `X=1<<16`, `Y=1<<17`). Blood expects the
    unified `dust_common.BTN_*` mask (`X=1<<2`, `Y=1<<3`, `L=1<<4`, `R=1<<5`,
    `UP=1<<8`, ... `START=1<<12`, `SELECT=1<<13`). A bridge must translate;
    never forward `NativeCore` mask bits directly.
  - Touch convention: the web shell and the new `platform/android` skeleton
    both scale bottom-screen touch to TSC 12-bit `0..4095` / `0..3071`; the
    legacy `frontend/android` UI passes raw `0..255` / `0..191` (the DS core
    masks raw input to 12 bits without rescaling). Pick one contract before
    cross-host parity checks; `scripts`/host tests only cover the new 12-bit
    path.

## 3. F4 web plan (recommended path)

Keep **Blood WASM core + minimal JS host** as the primary architecture. Do not
port Switchblade `site_web` or try to link/compile Switchblade `ui` code into
Dust's WASM build in F4 (no Switchblade code is vendored).

### Phase W1 — promote the current minimal host (low risk)

Implemented in the Blood workspace: `dust_wasm` exports savestate save/load,
`main_ram` and the DS battery ABI (`set_backup`/`backup_kind`/`battery_size`/
`battery_read`/`battery_write`); `desktop_web` is pure with 19 tests; the JS
shell has gamepad/touch/on-screen controls, accessibility status live region,
Save/Load State UI, drag-drop ROM/`.dstate`/`.sav`, battery import/download/
clear, Screenshot PNG capture, `server.py` dev server, PWA/offline shell
(`manifest.webmanifest` + `sw.js`, cache `dust-blood-v6`, Install App/Update &
Reload prompt controls) and headless Node checks; `run_e2e_wasm_rom.mjs` covers
5 homebrew ROMs plus shell/savestate/on-screen-touch/battery/drop/screenshot/
PWA-install-update E2E; `packages/wasm/web/check_static.py` validates 11 static
groups; `tools/verify_web.sh` chains the WASM build, WASM header check, Node E2E
core/ROMs+shell, static checks, `packages/wasm/web/tests/test_server.py`, and
the raw-CDP browser E2E (`tests/test_browser.mjs`, `DUST_WASM`/`DUST_ROM`, skip
if no Chromium unless `DUST_REQUIRE_BROWSER=1`). `--skip-build` preserves caller
`DUST_WASM`/`DUST_ROMS_DIR` (build mode uses freshly built target paths); the
browser stage reports `SKIP` distinctly from `OK`, and ROM generation runs
through the normal stage wrapper so failures print `RESULT: FAIL`.
CI runs the browser CDP E2E after the WASM Node E2E when Blood is available:
`Setup Chrome for WASM browser CDP E2E` uses `browser-actions/setup-chrome@v1`
with `install-dependencies: true`, and `Run Blood WASM browser CDP E2E` runs
`DUST_REQUIRE_BROWSER=1 node packages/wasm/web/tests/test_browser.mjs
target/dust_blood.wasm target/roms/homebrew_ds.nds` in `experiments/blood-dust`
with `DUST_BROWSER_BIN` from the `chrome-path` output; workflow YAML/run blocks
were validated locally, Actions were not executed locally. Still pending:
optional `desktop_web/check.mjs` standalone driver and real PWA OS
install/Firefox/Safari validation.

Implemented directly in `packages/wasm/web` + `packages/wasm` (there is no
separate `desktop_web` JS host package): tiny static JS host with no bundler.

1. **Core exports** in `packages/wasm/src/lib.blood`: `dust_wasm_save_state`
   and `dust_wasm_load_state` (two-phase size-query, same ABI as `packages/cabi`:
   `out_buf == 0`/short returns `-2` + needed bytes), `main_ram`, the battery
   ABI above, and `ds/ctr/nx_wasm_60f`. Keep `caps: []` and zero imports;
   `dust_wasm_screen_layout` is still not exported (canvas sizes stay in JS).
2. **Host responsibilities** (mirror `packages/wasm/web/app.js`):
   - Canvas/WebGL2: single RGBA8 texture updated from WASM memory; keep
     Canvas2D fallback; 3DS top+bottom packing stays in JS; no COOP/COEP.
   - Audio: keep `AudioWorklet` ring/resampler; post per-frame PCM only when
     non-silent; zero-fill sample tails; reset on load/reset.
   - Input: keep existing keyboard map (it already matches `dust_common.BTN_*`
     bits 0..13); add `navigator.getGamepads()` polling in the frame loop with
     standard-mapping buttons + axis deadzone/clamp to i16; keep pointer/touch
     mapping.
   - Shell state: use the tested `ShellState`/`ShellEvent` contract from
     `experiments/blood-dust/packages/desktop_web` (booting/running/paused/failed,
     reset/shutdown, reduced-motion flag) or keep JS state equivalent; if a
     Blood-side shell or a native Android bridge is added, use the 17-byte
     little-endian input packet (`encode_input`/`decode_input`) as the shared
     host snapshot format.
   - Accessibility: keep HTML controls and add an `aria-live`/`role=status`
     announcement (mode, console, pause/error, loaded file), plus keyboard focus
     handling and file-picker/drag-drop labels; canvas cannot expose a tree.
3. **Headless check**: add `packages/desktop_web/check.mjs` (Node 22, no Bun
   dependency required) modeled on Switchblade's external reference
   `/tmp/opencode/switchblade/tools/web/check.mjs` (not vendored or copied):
   - compile/instantiate `target/dust_blood.wasm`, assert
     `WebAssembly.Module.imports(mod).length === 0`;
   - feed the generated homebrew ROM from `target/roms/`, fake clock/rAF/DOM/
     WebGL/audio and assert first frame pixels/audio, pause/reset, input bits,
     savestate save/load roundtrip, and no retained-memory crash after heap
     growth.
4. **Commands** (from `experiments/blood-dust/`):

```bash
export PATH="$HOME/.blood/bin:$PATH"
# workspace pins 0.0.26:
BLOOD_TOOLCHAIN=local blood build dust_wasm \
  --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full \
  -o target/dust_blood.wasm
cp target/dust_blood.wasm packages/wasm/web/dust_blood.wasm
node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm
node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm
python3 packages/wasm/web/server.py --port 8080
python3 packages/wasm/web/check_static.py
```

`tools/verify_all.sh` builds WASM with `--opt 3 --lto full`, matching
README/bench; CI does the same (`--target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full`)
after caching/verifying Blood `0.0.26` (cache key `blood-toolchain-0.0.26-...` plus the
`Verify Blood toolchain version` step that fails unless `blood --version` reports `0.0.26`).
The static shell/PWA check (11 groups, including `dust-blood-v6` cache and
Install/Update wiring) runs without a browser and is part of
`tools/ci_checks.sh`; `verify_web.sh --skip-build` passes with a 974513-byte WASM, 11 static
groups, 51 dev-server checks, and the Chromium CDP browser E2E when Brave/Chrome/
Chromium is available (verified: Brave direct PASS, browser-less PATH reports
browser `SKIP` PASS, `DUST_REQUIRE_BROWSER=1` FAIL, custom `DUST_WASM`/
`DUST_ROMS_DIR` PASS, forced ROM failure prints `RESULT: FAIL`, SIGTERM cleanup
exits 143 with no leftovers). The CI workflow runs the browser stage after the Node
WASM E2E when Blood is available: `Setup Chrome for WASM browser CDP E2E`
(`browser-actions/setup-chrome@v1`, `install-dependencies: true`) followed by
`Run Blood WASM browser CDP E2E` (`DUST_REQUIRE_BROWSER=1 node
packages/wasm/web/tests/test_browser.mjs target/dust_blood.wasm
target/roms/homebrew_ds.nds` from `experiments/blood-dust`, with
`DUST_BROWSER_BIN` from the `chrome-path` output). Locally, `verify_web.sh` and
`test_browser.mjs` still skip without a browser unless `DUST_REQUIRE_BROWSER=1`.
Workflow YAML and shell run blocks were validated locally; GitHub Actions were
not executed locally.

### Phase W2 — optional Blood-owned UI shell (only after W1 proves need)

Trigger: editors/menus must be shared with desktop, or JS shell state/UI code
duplicates the desktop UI. Then:

- Reuse the official first-party Blood `ui` package (already used by
  `desktop_ui`) or extract a Dust-specific pure display-list/state package that
  emits quads/strokes/text runs and consumes host events, without native
  FFI/link dependencies; Switchblade's UI is architectural reference only, not
  vendored code.
- Add a Dust-owned web host package following the same pattern as Switchblade's
  external reference `tools/web` (`main.blood` + package with `Ffi` host
  symbols, `--allow-undefined --export-memory`; no code copied or vendored),
  staged by Dust's own workspace script analogous to Switchblade's
  `scripts/web-host.sh`; Dust's JS host follows the same pattern as
  Switchblade's `session.js`/`paint.js` (WGSL shapes + Canvas2D text/icons +
  ARIA status), without copying their code.
- Build/test with pinned Blood `0.0.26` + std-store and the official `ui`
  package (`package.lock`) if using the Blood-side UI package; keep this path
  separate from the zero-import `dust_wasm` bundle. Gate on: WASM
  size, WebGPU requirement/fallback, import count, accessibility parity, and
  deterministic Node check.

## 4. F4 Android plan (Kotlin/JNI host, no UI rewrite)

Goal: keep Compose screens and `NativeCore` call sites intact; swap the native
backend behind them to `libdust_blood_core.so` (arm64, API 28+).

### Phase A1 — build and package the core

Status: `platform/android` skeleton (classic Views, `minSdk = 28`, arm64-v8a
only) and `packages/android_jni` (JNI shim + Kotlin `NativeCore.kt`) exist;
`packages/android_jni/build_test.sh` passes host stub tests against
`libdust_blood_core.so`, and `platform/android/check_static.py` checks 12
static groups (required files, JNI exports, Kotlin/NativeCore calls, manifest/
Gradle, classic resources/theme/icons, sourceSets, `BTN_*` bits, app-private
savestate/battery persistence, screenshots, legacy references, Kotlin/KTS
balance, README/libs) in CI. `tools/verify_android.sh` runs the offline Android
verification chain (JNI host stub, C ABI artifacts, `platform/android/check_static.py`,
`build_apk.sh` syntax/`--help`/`--check` preflight, `--check` reported `SKIP` when
SDK/NDK/JDK/Gradle are missing) without Android SDK/NDK/Gradle/Kotlin;
`--skip-build` reuses existing `target/libdust_blood_core.so` and `target/dust_core.h`.
`platform/android/build_apk.sh` is the APK driver: strict argument parsing and
`--check` validates offline prerequisites (supported hosts Linux x86_64/macOS
arm64/x86_64, Windows rejected cleanly; exact release tokens only for Blood
0.0.26 even with `BLOOD_TOOLCHAIN=local`, Gradle 8.9+ for AGP 8.7.3 and JDK
17+, rejecting prerelease/suffix; NDK API 28 LLVM with portable NDK version
sorting; exact SDK `platforms/android-35/android.jar` +
`build-tools/35.0.0/aapt2`; JDK 17+ from canonicalized `JAVA_HOME`, macOS
`/usr/libexec/java_home -v 17+`, or `javac` fallback with
`release`/`bin/java`/`bin/javac` markers and `/usr` stub rejected; Gradle
`--version` probed with selected JDK `JAVA_HOME`/`PATH`; PATH-resolved tools
canonicalized absolute). Default/`--build` builds `dust_cabi` arm64 cdylib to
`jniLibs/arm64-v8a/libdust_blood_core.so`, compiles `dust_jni.c` with NDK clang
(`-Wl,--no-undefined -Wl,-z,max-page-size=16384`; core `.so` 16 KB ELF alignment
still depends on the Blood linker) and runs Gradle `:app:assembleDebug`,
optional `--out-dir`; build mode may need network access for Gradle deps.
Preflight reports `MISSING_PREREQUISITES` cleanly and creates nothing until it
passes, then creates target/`jniLibs` (synthetic `READY`, fake
`--build --out-dir` and negative version fixtures verified).
`platform/android/.gitignore` ignores `app/build/`, `app/src/main/jniLibs/`,
`.gradle/` and `local.properties`. The real NDK arm64 cross-compile/APK build
and on-device persistence run were **not** run here (missing NDK/JDK/SDK/Gradle);
`frontend/android` Rust flavor remains untouched.

- Add a `bloodCore` Android product flavor/build variant (or a separate spike
  app module) with `minSdk = 28`, `abiFilters = arm64-v8a`; leave the default
  Rust/`minSdk 26` flavor untouched.
- Stage `libdust_blood_core.so` at
  `frontend/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so`.
- Exact commands:

```bash
# dry run (works without NDK; reports MISSING_NDK_SYSROOT until NDK set)
frontend/android/rust/build_blood_android.sh --check

# Blood APK driver: offline prereq check, then build (reports MISSING_PREREQUISITES)
experiments/blood-dust/platform/android/build_apk.sh --help
experiments/blood-dust/platform/android/build_apk.sh --check
experiments/blood-dust/platform/android/build_apk.sh --build --out-dir target/apk

ANDROID_NDK_HOME=/path/to/android-ndk-r27 \
  frontend/android/rust/build_blood_android.sh
# equivalent from experiments/blood-dust:
# BLOOD_CC=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang \
#   blood build packages/cabi --emit cdylib --release --target android-arm64 \
#   -o ../../frontend/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so
```

### Phase A2 — thin C JNI bridge

Do **not** rewrite Kotlin UI. Implement the existing
`Java_com_dust_android_NativeCore_native*` JNI symbols in a small C shim
(compiled to `libdust_android.so` for the Blood flavor, or a new library loaded
only by that flavor) that calls the C ABI in `target/dust_core.h`.
Status: `packages/android_jni` implements this shim for
`com.torratdev.dust.NativeCore` (not the old `com.dust.android` symbols) with
battery and audio helpers; `platform/android/EmulatorHost.kt` uses it with a
classic `AudioTrack` stream (not AAudio) and a locked PCM ring.

- `nativeCreate(configJson)`: allocate host state, start one dedicated emulator
  thread, call `blood_thread_enter()` on that thread before any Blood call, and
  keep all Blood calls serialized on it. The precious thread-local rule from
  `common/emu-api/src/blood.rs` applies: never `dlclose`/`FreeLibrary` a
  successfully loaded Blood library (TLS teardown crashes); keep it for process
  lifetime. Resolve/link `dust_core_*` from `libdust_blood_core.so`.
- `nativeLoadRom(handle, romFd, savePath)`: read the fd into a buffer and call
  `dust_core_create(console_kind, rom_ptr, rom_len)`; select DS by default (or
  detect by header as Kotlin/extension dictates). C ABI now exposes battery
  backup calls (`set_backup`, `battery_size/read/write`); the skeleton wires
  them to app-private `filesDir/<rom-stem>.sav` sidecars with autosave interval
  and pause/destroy flush (static-checked only, not run on a device), plus
  quick/numbered savestates under `filesDir/states/`.
- `nativeSetInput`: translate `DsKey` bits to `dust_common.BTN_*` (table in
  §2), pass `touchX/Y` with the chosen 0..255/0..191 or 12-bit convention, call
  `dust_core_set_input`.
- `nativeSetSurface`: capture `ANativeWindow_fromSurface(env, surface)` (release
  on null/destroy). Emulator thread runs `dust_core_run_frame` at 60 Hz, then
  blits `fb` pixels to the window (`ANativeWindow_lock` + RGBA copy for spike;
  GLES/Vulkan later); use `dust_core_screen_layout` for DS/3DS stacking and
  Switch size. Handle `Surface` recreation and pause/resume safely.
- **Audio**: C ABI returns interleaved i16 stereo samples plus per-core rate/
  channel/count/read helpers. `platform/android` now has a blocking `AudioTrack`
  output with a small ring (platform resampling, fail-muted fallback); a
  low-latency AAudio output with explicit resampling (32768/32728/48000 Hz) is
  still pending and was not run on a device.
- `nativeSetPaused`: stop advancing frames (and pause audio). `nativeSetTurbo`:
  no Blood turbo API; either ignore or run N frames per tick (cap 4) for the
  spike; return `jit_active = 0.0` in `nativeGetStats` because Blood cores are
  interpreted. `nativeSetThermalStatus`: store/ignore in F4.
- `nativeSaveState`/`nativeLoadState`: use polled two-phase
  `dust_core_save_state`/`dust_core_load_state` and write/read `statePath` in
  the shim (or return bytes to Kotlin); existing Kotlin quick save/load stays.
- `nativeGetStats`: compute emu/display FPS in the shim and return
  `[emuFps, dispFps, 0.0f]` so the existing HUD continues to work.

### Phase A3 — verification

1. C ABI smoke on host: build native `libdust_blood_core.so` and run
   `packages/cabi/test_cabi.c` against it (or extend it) to confirm hashes,
   savestate, and GPU-command stream before cross-compiling.
2. NDK arm64 build + `llvm-readelf -d`/`file` check of
   `libdust_blood_core.so` (needs API 28 `crtbegin_so.o`; confirm NDK env in CI).
3. Emulator/device test: launch a homebrew DS ROM, verify 60 FPS, input map
   (especially `X`/`Y`/`L`/`R`/`Start`/`Select`), touchscreen, pause, save/load,
   audio output, and surface recreation. Compare `fb_hash` for 30 frames with
   `target/roms/homebrew_ds.nds` (`0xd441745aa1af2325`) using the same frame
   input schedule.
4. Cross-check with `frontend/android/rust/BLOOD_CORE.md` for the existing
   dynamic-loader constraints (`minSdk 28`, arm64 only, no `dlclose`).

## 5. Open gaps / decisions

- Verify real arm64 cross-compile with an NDK, APK build and on-device run:
  `platform/android/build_apk.sh` exists and its `--check`/build preflight was
  verified with synthetic `READY`/negative version fixtures and a fake
  `--build --out-dir` flow (`tools/verify_android.sh` PASS), but no real APK
  was built here (missing NDK/JDK/SDK/Gradle); `platform/android` + `android_jni` otherwise
  remain host-stub/static only and `kotlin/NativeCore.kt` was not compiled with
  `kotlinc` by the stub harness.
- C JNI shim direction is implemented in `packages/android_jni` over
  `libdust_blood_core.so` (Rust JNI host untouched); old `frontend/android`
  Compose flow and DS-key/touch bridge still need porting to `android_jni`.
- Android host still needs full UI (on-screen controller/HUD/file picker/slot
  browser), a real built/on-device APK (driver `build_apk.sh` exists) and a
  low-latency AAudio path with resampling;
  savestate/battery persistence and the `Shot` screenshot path are wired
  app-private and static-checked only (12 groups), and touch/keyboard/gamepad
  mapping is untested on a device.
- Web shell still needs a standalone `desktop_web/check.mjs` deterministic
  driver (current checks live in `run_e2e_wasm_rom.mjs` and `tools/verify_web.sh`);
  `test_browser.mjs` covers Chromium service-worker registration/control, cache
  and precached assets, manifest/installability, offline reload, ROM load,
  frames, save/load, PNG screenshot (`dust-homebrew_ds-*`), cleanup on
  SIGINT/SIGTERM (`DevToolsActivePort` with stderr fallback), uncaught
  exceptions, and stubbed suspended-audio gesture resume (bounded initial
  resume, no repeated-load re-arm, real listener add/remove, 500 ms pending
  timeout retry, rejection fallback, `addModule` failure close/reset/retry).
  CI runs it after
  the Node WASM E2E when Blood is available (`browser-actions/setup-chrome@v1`
  with `install-dependencies: true`, then `DUST_REQUIRE_BROWSER=1` with
  `DUST_BROWSER_BIN` from `chrome-path`; workflow YAML/run blocks validated
  locally, Actions not executed locally); locally it skips without a browser
  unless `DUST_REQUIRE_BROWSER=1`. Real PWA OS install, Firefox and Safari
  remain manual/unverified, including real Safari/Firefox autoplay gesture
  behavior (only stubbed suspended-audio behavior is automated). Battery/import-export/drop/PWA prompt paths still
  rely on the Node VM E2E stubs rather than the browser stage.
- Input/touch conventions: `desktop_web` maps lower-screen touch to TSC
  0..4095x0..3071 and documents unified `dust_common.BTN_*` bits; the new
  `platform/android` skeleton uses the same 12-bit touch mapping and unified
  `BTN_*` bits (never legacy `DsKey` order), while legacy `frontend/android`
  still uses raw 0..255/0..191 touch.
- For web UI shell reuse, Switchblade (reference only, not vendored) has no
  WASM/web host Dust can link against, and the official Blood `ui` package used
  by `desktop_ui` is currently native/Linux-host-oriented rather than a WASM
  target; a Blood-side display-list layer needs a WebGPU-capable host
  (`--allow-undefined`), so keep the zero-import minimal JS host as F4's
  production path.
