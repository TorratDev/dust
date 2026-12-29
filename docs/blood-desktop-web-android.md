# Blood F4 Plan: Web and Android Hosts for Dust

Status: investigation + spike, no production host changes. Scope is Dust's
Blood DS/3DS/Switch cores on the web (WASM) and Android (arm64). Reference
checkout studied: `/tmp/opencode/switchblade` (`tools/web`, `scripts/web-host.sh`,
`site/assets/app`).

## 1. What Switchblade's web host actually does

| Piece | Path | Finding |
| --- | --- | --- |
| Build | `/tmp/opencode/switchblade/tools/web/build.sh` | Sources `scripts/toolchain.sh` (pins Blood `0.0.26` + sealed std-store) and `scripts/web-host.sh`; stages all `src/` + `libs/*` into a temp workspace and calls `build_web_host` -> `blood build site_web --cdylib --target wasm32-unknown-unknown --opt z --lto full -o site/assets/app/switchblade.wasm`; copies `libs/gui2/linux/shaders.wgsl` and `tools/web/panel.wgsl`. Output is committed. |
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
  `dust_wasm_create/destroy/set_input/run_frame/reset/main_ram` and
  `ds/ctr/nx_wasm_60f`.
- **Existing web shell**: `experiments/blood-dust/packages/wasm/web/`
  (`index.html`, `app.js`, `audio-worklet.js`) is already the minimal-host
  shape: vanilla ES modules (no npm/webpack), no COOP/COEP, WebGL2 RGBA blit
  with Canvas2D fallback, `AudioWorklet` ring/resampler, keyboard + mouse/touch,
  fixed 60 Hz pacing capped at 3 frames/rAF, console picker for DS/3DS/Switch.
  It is missing gamepad input, accessibility live-region semantics, savestate
  exports, and a full headless shell check (only a VM stub in
  `run_e2e_wasm_rom.mjs`).
- **Savestate mismatch**: `packages/wasm/web/app.js` already feature-detects
  `dust_wasm_save_state` / `dust_wasm_load_state` (two-phase size query), but
  `packages/wasm/src/lib.blood` does not export them; `packages/cabi` does.
- **C ABI**: `experiments/blood-dust/packages/cabi` (`libdust_blood_core.so`,
  header `target/dust_core.h`) already exposes create/destroy, set_input,
  run_frame (pixels + i16 audio), GPU command stream, reset, save/load state,
  read/write memory, and `dust_core_screen_layout`. There is no battery-save
  file API or console-detect-from-fd helper in the C ABI.
- **Android UI/core split**: `frontend/android/app/src/main/java/com/dust/android/`
  (`MainActivity.kt`, `EmulatorActivity.kt`, `NativeCore.kt`, `RomRepository.kt`,
  `ui/EmulatorScreen.kt`, `ui/LibraryScreen.kt`) is Compose UI over a `SurfaceView`
  and `NativeCore` JNI methods. The current library is Rust `libdust_android.so`
  (`frontend/android/rust/src/lib.rs`), which owns the emulator thread, surface,
  AAudio, and stats. The Rust crate declares a non-default `blood-core` feature,
  but `frontend/android/rust/src/lib.rs` has no Blood code path yet.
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
  - Android touch UI passes `touchX/touchY` in 0..255 / 0..191; Blood DS
    `ds_apply_input` accepts them raw (masked to 12 bits) just like the Rust
    engine, while the web shell scales to TSC 0..4095 / 0..3071. Pick one
    convention before cross-host parity checks.

## 3. F4 web plan (recommended path)

Keep **Blood WASM core + minimal JS host** as the primary architecture. Do not
port Switchblade `site_web` or try to link/compile Switchblade `ui` code into
Dust's WASM build in F4 (no Switchblade code is vendored).

### Phase W1 — promote the current minimal host (low risk)

Target layout (future change; existing `packages/wasm/web` and `packages/wasm`
are untouched by this spike): `packages/desktop_web/` with a tiny static JS host
and no bundler.

1. **Core exports** in `packages/wasm/src/lib.blood`: add
   `dust_wasm_save_state` and `dust_wasm_load_state` with the same two-phase
   size-query behavior as `packages/cabi` (`out_buf == 0`/short returns `-2` +
   needed bytes), and `dust_wasm_screen_layout` if the JS host should not
   hardcode console sizes. Keep `caps: []` and zero imports.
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
   dependency required) modeled on `tools/web/check.mjs`:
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
python3 -m http.server 8080 --directory packages/wasm/web
```

`tools/verify_all.sh` currently builds WASM with `--opt z` while README/bench
use `--opt 3 --lto full`; unify this in F4 (use opt 3 + LTO for release shell).

### Phase W2 — optional Blood-owned UI shell (only after W1 proves need)

Trigger: editors/menus must be shared with desktop, or JS shell state/UI code
duplicates the desktop UI. Then:

- Reuse the official first-party Blood `ui` package (already used by
  `desktop_ui`) or extract a Dust-specific pure display-list/state package that
  emits quads/strokes/text runs and consumes host events, without native
  FFI/link dependencies; Switchblade's UI is architectural reference only, not
  vendored code.
- Add a web host package analogous to `tools/web` (`main.blood` + package with
  `Ffi` host symbols, `--allow-undefined --export-memory`), staged by a
  workspace copy script like `scripts/web-host.sh`; JS side mirrors
  `session.js`/`paint.js` (WGSL shapes + Canvas2D text/icons + ARIA status).
- Build/test with pinned Blood `0.0.26` + std-store and the official `ui`
  package (`package.lock`) if using the Blood-side UI package; keep this path
  separate from the zero-import `dust_wasm` bundle. Gate on: WASM
  size, WebGPU requirement/fallback, import count, accessibility parity, and
  deterministic Node check.

## 4. F4 Android plan (Kotlin/JNI host, no UI rewrite)

Goal: keep Compose screens and `NativeCore` call sites intact; swap the native
backend behind them to `libdust_blood_core.so` (arm64, API 28+).

### Phase A1 — build and package the core

- Add a `bloodCore` Android product flavor/build variant (or a separate spike
  app module) with `minSdk = 28`, `abiFilters = arm64-v8a`; leave the default
  Rust/`minSdk 26` flavor untouched.
- Stage `libdust_blood_core.so` at
  `frontend/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so`.
- Exact commands:

```bash
# dry run (works without NDK; reports MISSING_NDK_SYSROOT until NDK set)
frontend/android/rust/build_blood_android.sh --check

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
only by that flavor) that calls the C ABI in `target/dust_core.h`:

- `nativeCreate(configJson)`: allocate host state, start one dedicated emulator
  thread, call `blood_thread_enter()` on that thread before any Blood call, and
  keep all Blood calls serialized on it. The precious thread-local rule from
  `common/emu-api/src/blood.rs` applies: never `dlclose`/`FreeLibrary` a
  successfully loaded Blood library (TLS teardown crashes); keep it for process
  lifetime. Resolve/link `dust_core_*` from `libdust_blood_core.so`.
- `nativeLoadRom(handle, romFd, savePath)`: read the fd into a buffer and call
  `dust_core_create(console_kind, rom_ptr, rom_len)`; select DS by default (or
  detect by header as Kotlin/extension dictates). Gap: C ABI has no cartridge
  battery-save file load/save; keep savePath in the shim and add explicit C ABI
  calls or accept missing battery saves for the F4 spike.
- `nativeSetInput`: translate `DsKey` bits to `dust_common.BTN_*` (table in
  §2), pass `touchX/Y` with the chosen 0..255/0..191 or 12-bit convention, call
  `dust_core_set_input`.
- `nativeSetSurface`: capture `ANativeWindow_fromSurface(env, surface)` (release
  on null/destroy). Emulator thread runs `dust_core_run_frame` at 60 Hz, then
  blits `fb` pixels to the window (`ANativeWindow_lock` + RGBA copy for spike;
  GLES/Vulkan later); use `dust_core_screen_layout` for DS/3DS stacking and
  Switch size. Handle `Surface` recreation and pause/resume safely.
- **Audio**: C ABI returns interleaved i16 stereo samples. Add an AAudio output
  (API 26+, compatible with minSdk 28) with a small ring buffer; resample
  32768/32728/48000 Hz to the device rate as the web AudioWorklet does.
  Gap: no audio implementation exists in `packages/cabi`; this is the largest
  new Android host piece.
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

- Verify real arm64 cross-compile with an NDK (currently only `--check` dry run
  was possible; `MISSING_NDK_SYSROOT`).
- Decide whether Android uses a C JNI shim over `libdust_blood_core.so` (plan
  above) or extends the existing Rust JNI host with `blood-core`; the C shim
  removes Rust from the Blood path and matches the Kotlin/JNI request.
- Add Android audio output and battery-save persistence to the host; C ABI
  currently returns framebuffer/audio per frame and savestates only.
- Add savestate exports to `dust_wasm` and use one deterministic Node shell
  check instead of browser-only manual testing.
- Resolve the input/touch conventions (unified button bits, 12-bit TSC vs
  UI 0..255 coordinates) in one shared contract; the pure `dust_desktop_web`
  package is the seed for the input packet/state contract.
- For web UI shell reuse, Switchblade (reference only, not vendored) has no
  WASM/web host Dust can link against, and the official Blood `ui` package used
  by `desktop_ui` is currently native/Linux-host-oriented rather than a WASM
  target; a Blood-side display-list layer needs a WebGPU-capable host
  (`--allow-undefined`), so keep the zero-import minimal JS host as F4's
  production path.
