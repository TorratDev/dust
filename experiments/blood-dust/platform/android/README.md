# Dust Blood Android host skeleton (F4, arm64)

Minimal classic-Views Android host for the Blood DS core. It keeps the
UI/surface/input/audio host native (Kotlin + Android framework views) and the
core/domain in Blood behind the existing C ABI:

```text
MainActivity (SurfaceView, touch, keys/gamepad, lifecycle)
  -> EmulatorHost (one dedicated emulator thread + AudioTrack + framebuffer)
    -> com.torratdev.dust.NativeCore / DustCore
         (packages/android_jni/kotlin/NativeCore.kt, compiled via sourceSets)
      -> libdust_jni.so (packages/android_jni/c/dust_jni.c)
        -> libdust_blood_core.so (packages/cabi -> Blood dust_cabi, arm64-v8a)
          -> dust_core_* C ABI + Blood runtime
```

This is a skeleton, not a complete emulator UI. It reuses the existing
`android_jni` Kotlin wrapper (`NativeCore`, `DustCore`, `InputState`,
`ScreenLayout`) and `c/dust_jni.h` exports unchanged. No AndroidX/Compose
dependencies are used; `MainActivity` extends `android.app.Activity`.

## Layout

- `app/` — Gradle/Kotlin project (`com.torratdev.dust`, `minSdk = 28`,
  `compileSdk/targetSdk = 35`, `arm64-v8a` only).
  - `app/src/main/java/com/torratdev/dust/MainActivity.kt` — SurfaceView,
    touch mapping, keyboard/gamepad input, status overlay, quick save/load
    keys, screenshot `Shot` button, pause/resume/destroy.
  - `app/src/main/java/com/torratdev/dust/EmulatorHost.kt` — emulator thread,
    `DustCore` lifecycle, framebuffer conversion + `lockCanvas` blit,
    `AudioTrack` + PCM ring, `threadEnter`/`threadLeave`, app-private
    savestate/battery persistence and PNG screenshot capture.
  - `app/src/main/AndroidManifest.xml` — single landscape game activity,
    `@style/AppTheme`, `@string/app_name`, adaptive launcher icons.
  - `app/src/main/res/` — classic framework resources (no AndroidX):
    - `values/colors.xml` — Dust dark palette (`#0E1015` background,
      `#151922` surface, `#2B3245` border, `#E8ECF2` text, `#D93F48`
      blood accent, `#FF8A8F` highlight).
    - `values/themes.xml` — `AppTheme` with parent
      `@android:style/Theme.Material.NoActionBar`, dark window/status/nav
      bars, blood accent, `windowFullscreen`/`windowNoTitle`, and
      `windowLayoutInDisplayCutoutMode=shortEdges` for landscape cutouts.
    - `values/strings.xml` — `app_name` (`Dust Blood`).
    - `drawable/ic_launcher_foreground.xml` — 108dp vector blood-drop motif
      inside the adaptive-icon safe zone; `drawable/ic_launcher_background.xml`
      — dark solid shape using `@color/ic_launcher_background`.
    - `mipmap-anydpi-v26/ic_launcher.xml` and `ic_launcher_round.xml` —
      adaptive icons combining the background/foreground drawables.
  - `app/src/main/jniLibs/arm64-v8a/` — **not committed**; stage
    `libdust_blood_core.so` and `libdust_jni.so` here before building the APK.
- `NativeCore.kt` is compiled directly from
  `../../../packages/android_jni/kotlin` (relative to `platform/android/app`,
  i.e. `experiments/blood-dust/packages/android_jni/kotlin`) via the
  `sourceSets` block in `app/build.gradle.kts`.

## Prerequisites

- Supported host platforms: Linux `x86_64` and macOS `arm64`/`x86_64`
  (macOS system bash 3.2 is supported under `set -u`). Windows is not
  supported: `build_apk.sh` rejects Windows hosts (`MINGW`/`MSYS`/`CYGWIN`)
  clearly at preflight instead of probing `.exe`/`.cmd` tools.
- Android Studio or command-line Android SDK with `compileSdk 35` platform
  (`platforms/android-35/android.jar`) and build-tools `35.0.0`
  (`build-tools/35.0.0/aapt2`), plus platform tools (`adb`).
- Android NDK (r26/r27 or similar) with the LLVM prebuilt toolchain
  (`$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/<host>/bin/`). The NDK dir
  must contain API 28 sysroot bits, notably
  `sysroot/usr/lib/aarch64-linux-android/28/crtbegin_so.o`.
- JDK 17+ (`javac -version` must be a numeric release version; prerelease or
  suffixed versions are rejected). `build_apk.sh` resolves the JDK from
  `JAVA_HOME`, then on macOS `/usr/libexec/java_home -v 17+` when available,
  then the real `javac` path on `PATH`; fallback JDK roots must contain
  `release`, `bin/java`, and `bin/javac` markers, and `/usr` is rejected as a
  macOS `javac` stub root.
- Gradle 8.9+ (AGP `8.7.3` requires at least Gradle 8.9; Kotlin plugin is
  `2.0.21`); only numeric release versions such as `Gradle 8.9` pass,
  prerelease/suffix versions such as `Gradle 8.9-rc-1` are rejected.
  `build_apk.sh` resolves Gradle from `GRADLE_BIN` or `gradle` on `PATH` and
  validates it with `"$GRADLE_BIN" --version` using the internally resolved
  `JDK_HOME` (from `JAVA_HOME` or fallback) as `JAVA_HOME`, with
  `${JDK_HOME}/bin` prepended to `PATH`, matching the build invocation.
- Blood toolchain matching the workspace pin exactly (`workspace.blood` pins
  `0.0.26`; `blood --version` must report the exact release token `0.0.26`).
  Prerelease/suffix versions such as `0.0.26-rc1`, `0.0.26.1`, or `0.0.26dev`
  are rejected. `BLOOD_TOOLCHAIN=local` is supported but does not bypass the
  version check. From this environment's layout:
  ```bash
  export PATH="$HOME/.blood/bin:$PATH"
  export BLOOD_TOOLCHAIN=local
  blood --version   # must print 0.0.26
  ```
- Target ABI is **arm64-v8a / API 28+ only**: Blood supports only
  `--target android-arm64` `cdylib` on Android (resolved triple
  `aarch64-unknown-linux-android28`; aliases accepted include
  `aarch64-linux-android`, `aarch64-linux-android28`,
  `aarch64-unknown-linux-android28`). `x86_64`/`armeabi-v7a` and
  `--emit staticlib` are not supported.

## Build script (`build_apk.sh`)

`platform/android/build_apk.sh` automates the three steps below:

```bash
platform/android/build_apk.sh --help
platform/android/build_apk.sh --check
platform/android/build_apk.sh --build [--out-dir <dir>]
```

- `--check` is offline/read-only: it writes no files and runs no build, only
  prerequisite queries and version checks. It validates the supported host
  (Linux `x86_64` or macOS `arm64`/`x86_64`; Windows is rejected), the Blood
  workspace and exact CLI release token `0.0.26` (`blood --version`;
  `BLOOD_TOOLCHAIN=local` still requires `0.0.26`; `0.0.26-rc1`, `0.0.26.1`,
  `0.0.26dev` are rejected), Android SDK platform `android-35` (`android.jar`)
  and build-tools `35.0.0` (`aapt2`), NDK API 28 LLVM
  toolchain/sysroot (`clang`/`ld.lld`/`crtbegin_so.o`), JDK 17+ release
  numeric `javac -version` (canonicalized `JAVA_HOME`, macOS
  `/usr/libexec/java_home -v 17+`, or a `javac`-derived root with
  `release`/`bin/java`/`bin/javac` markers and `/usr` rejected) and Gradle
  8.9+ release numeric `"$GRADLE_BIN" --version` (from `GRADLE_BIN` or
  `gradle` on `PATH`) run with resolved `JDK_HOME` in `JAVA_HOME`/`PATH`
  (AGP 8.7.3 minimum; e.g. `Gradle 8.9-rc-1` rejected).
  It lists missing/mismatched prerequisites with exact env vars/paths and
  exits nonzero unless `STATUS: READY`.
- PATH-resolved `blood` and `gradle` tools are canonicalized to absolute
  paths (`abs_path`) before the build subshells `cd`; prerequisite tracking
  uses a scalar missing count so empty-array expansion works on bash 3.2.
- Build mode (default) runs the same preflight before creating anything, then
  `mkdir -p target` and the jniLibs directory, stages
  `libdust_blood_core.so` via `blood build dust_cabi ... --target
  android-arm64` with `--emit-header target/dust_core.h`, compiles
  `libdust_jni.so` with the NDK clang wrapper into
  `platform/android/app/src/main/jniLibs/arm64-v8a/` using
  `-Wl,--no-undefined -Wl,-z,max-page-size=16384` (16 KB page-aligned ELF
  segment; the Blood-built core `.so` alignment depends on its own linker),
  and runs `gradle :app:assembleDebug` from `platform/android/`. Gradle may
  need network access (or a warm cache) to fetch AGP/Kotlin plugins and
  Android dependencies on the first build. `--out-dir` copies `app-debug.apk`
  there after a successful build.
- Build artifacts (`app/build/`, `build/`, `.gradle/`, `.kotlin/`, `.cxx/`,
  `local.properties`, `app/src/main/jniLibs/`, `*.apk`, `*.aab`) are ignored
  by `platform/android/.gitignore` and are not committed.
- Status here: `bash -n`, `--help`, `--check` missing-prerequisite output,
  argument-error cases, a synthetic fake-tool READY preflight, a fake
  `--build --out-dir` flow, and negative prerelease/suffix fixtures (Blood
  `0.0.26-rc1`/`0.0.26.1`/`0.0.26dev`, Gradle `8.9-rc-1`, JDK `17.0.10-rc1`)
  were verified; `tools/verify_android.sh` and `check_static.py` pass. No real APK was built because this environment
  lacks NDK, JDK, Gradle and Android SDK; static checks and the JNI host stub
  remain the only executed real verification.

## 1. Cross-compile `libdust_blood_core.so`

Run from `experiments/blood-dust/` (`$NDK` is your NDK root; adjust host tag
on macOS, e.g. `darwin-arm64`):

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r27
export TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64"
export BLOOD_CC="$TOOLCHAIN/bin/aarch64-linux-android28-clang"
export BLOOD_TOOLCHAIN=local

mkdir -p target platform/android/app/src/main/jniLibs/arm64-v8a

blood build dust_cabi --release --opt 3 --lto full --emit cdylib \
  --emit-header target/dust_core.h --target android-arm64 \
  -o platform/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so
```

Notes:

- `dust_cabi` is the workspace package (`packages/cabi`, manifest
  `name: "dust_cabi"`). `--target android-arm64` is the target name documented
  for Blood Android cdylib builds and used by
  `frontend/android/rust/build_blood_android.sh` (that script's `--check`
  validates the NDK/workspace plan without building).
- Target naming/alias support was confirmed from docs/scripts and
  `frontend/android/rust/build_blood_android.sh`; the actual cross-compile was
  **not** run in this environment (no NDK). If your Blood build rejects
  `--target android-arm64`, try the accepted alias `aarch64-linux-android28`
  (or the triple `aarch64-unknown-linux-android28`) with the same
  `BLOOD_CC` wrapper; if that still fails, use the NDK clang given by
  `blood --help`/toolchain release notes and verify the result with
  `llvm-readelf` (below) before packaging. Do not substitute a static lib.
- `--emit-header target/dust_core.h` refreshes the C ABI header used by
  `c/dust_jni.c`; omit it if the existing header is current.

## 2. Build `libdust_jni.so`

From `experiments/blood-dust/` with the same NDK env:

```bash
JNI_DIR=platform/android/app/src/main/jniLibs/arm64-v8a
"$TOOLCHAIN/bin/aarch64-linux-android28-clang" \
  -std=c11 -O2 -fPIC -shared -Wall -Wextra -Werror \
  -I target -I packages/android_jni/c \
  packages/android_jni/c/dust_jni.c \
  -L "$JNI_DIR" -Wl,-soname,libdust_jni.so \
  -Wl,--no-undefined -Wl,-z,max-page-size=16384 \
  -ldust_blood_core -o "$JNI_DIR/libdust_jni.so"
```

Notes:

- `-Wl,--no-undefined` rejects unresolved symbols at link time and
  `-Wl,-z,max-page-size=16384` makes the JNI `.so`'s PT_LOAD segments 16 KB
  page-aligned for Android 15+ 16 KB-page devices (supported by NDK lld).
  `build_apk.sh` passes both flags; the Blood-produced
  `libdust_blood_core.so` is not linked here, so its segment alignment should
  be checked with `llvm-readelf -l` on a real NDK build.
- `packages/android_jni/c/dust_jni.c` is the JNI marshalling shim over
  `target/dust_core.h`; it exports
  `Java_com_torratdev_dust_NativeCore_native*` for `NativeCore.kt`.
- Do **not** `dlclose`/unload either `.so`; Blood's thread-local teardown is
  not unload-safe. Load `libdust_blood_core.so` before `libdust_jni.so`
  (`libdust_jni.so` has `DT_NEEDED libdust_blood_core.so`), which
  `EmulatorHost.kt` does in its companion `init`.
- Optional static checks with NDK LLVM tools:
  ```bash
  "$TOOLCHAIN/bin/llvm-readelf" -h "$JNI_DIR/libdust_blood_core.so" | grep -E 'Machine|Type'
  "$TOOLCHAIN/bin/llvm-readelf" -d "$JNI_DIR/libdust_jni.so" | grep NEEDED
  "$TOOLCHAIN/bin/llvm-nm" -D --defined-only "$JNI_DIR/libdust_jni.so" | \
    grep Java_com_torratdev_dust_NativeCore_nativeThreadEnter
  ```
  Expect AArch64 shared objects and `NEEDED libdust_blood_core.so`.
- Alternative: add `packages/android_jni/c/dust_jni.c` to an NDK CMake/ndk-build
  target with includes `experiments/blood-dust/target` and
  `packages/android_jni/c`, and link the staged `libdust_blood_core.so`. This
  skeleton intentionally uses prebuilt `jniLibs` only, so no CMake file is
  included.

## 3. Build and run the app

From `experiments/blood-dust/platform/android/`:

```bash
# Optional ROM asset (no ROM is bundled; use a homebrew ROM you have rights to)
mkdir -p app/src/main/assets
cp ../../target/roms/homebrew_ds.nds app/src/main/assets/game.nds

# No Gradle wrapper is committed; use Gradle 8.9+ or open in Android Studio
# (first build may need network access for Gradle plugins/dependencies)
gradle :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n com.torratdev.dust/.MainActivity
```

- ROM loading: `MainActivity` reads `assets/game.nds`; alternatively pass
  `--es rom <path>` in the launch intent for a readable file path (for example
  an app-private path on a debuggable build). No BIOS, firmware, or ROM files
  are included.
- With Android Studio, open `experiments/blood-dust/platform/android` as the
  project root. AGP/Kotlin versions in `build.gradle.kts` are placeholders for
  this skeleton and may need matching the installed SDK/Studio; there is no
  `local.properties` committed.
- The app has no on-screen controller, file picker, or full save-slot UI.
  Savestate quick save/load and battery persistence are wired to app-private
  `filesDir` storage (see below); volume-up/down trigger quick save/load, a
  small top-right `Shot` button calls `EmulatorHost.captureScreenshot()`, and
  a small top-left status line reports results.

## Threading rules

- **Libraries**: load `libdust_blood_core` then `libdust_jni` once per process
  with `System.loadLibrary("dust_blood_core")` followed by
  `System.loadLibrary("dust_jni")`; never unload/`dlclose`. Loading happens in
  `EmulatorHost`'s companion `init`.
- **One emulator thread**: `EmulatorHost` creates one `"dust-emulator"` thread.
  It calls `NativeCore.threadEnter()` once before any core call and
  `NativeCore.threadLeave()` once in `finally` before exiting. Every
  `DustCore` call (`create`, `framebufferLayout`, `setInput`, `runFrame`,
  `audioSampleCount`/`readAudio`, `close`) runs serially on that thread.
- **UI thread**: only calls `EmulatorHost` setters/flags (`setButton`,
  `setAxes`, `setTouch`, `setPaused`), surface callbacks, and the queued
  persistence/screenshot methods (`saveState`, `loadState`, `deleteState`,
  `flushBattery`, `captureScreenshot`). Input is stored as an immutable `InputState` copy under a
  lock; the emulator thread snapshots it once per frame. The UI thread never
  touches `DustCore`; persistence requests are queued to the emulator thread
  under `emulatorLock` and run serially between frames (also while paused, so
  lifecycle flush works with no surface).
- **Audio thread**: owns only `AudioTrack` and drains the PCM ring; it never
  calls JNI or `DustCore`. The emulator thread is the sole producer.
- **Surface lifecycle**: `surfaceChanged` marks the surface ready;
  `surfaceDestroyed` takes the same lock as `drawFrame` and marks it not ready
  before returning, so no `lockCanvas`/`unlockCanvasAndPost` races surface
  teardown. While paused or without a ready surface the emulator thread sleeps
  and does not advance frames. `onDestroy`/`destroy` stops the loop, joins the
  threads, flushes the battery on the emulator thread, closes the `DustCore`
  on the emulator thread, and then calls `threadLeave`.
- **No audio/JNI callbacks into Blood**: the C ABI is polled (`runFrame` on the
  emulator thread); there is no native callback thread.

## Audio (AAudio target, AudioTrack skeleton)

- The target architecture is a low-latency AAudio output stream whose data
  callback pulls interleaved i16 stereo PCM from a ring buffer filled by
  `nativeReadAudio`/`readAudio` (or `runFrame`'s audio array), with host
  resampling when the core rate differs from the device rate. `packages/cabi`
  does not create an audio callback/thread itself; the host owns output.
- This skeleton deliberately uses classic `AudioTrack` (API 23+
  `AudioTrack.Builder`, stream mode, blocking `write`) instead of AAudio to
  avoid AAudio callback/API complexity in an untested skeleton. Each frame the
  emulator thread reads `audioSampleCount()`, copies with `readAudio(scratch)`,
  and pushes interleaved i16 stereo samples into a small locked ring; the
  `"dust-audio"` thread pops 1024-sample chunks (even sample count for stereo)
  and writes them to `AudioTrack` at the core-reported rate
  (`audioSampleRate()`, DS is 32768 Hz, 2 channels). `AudioTrack` is opened in
  normal stream mode, so the platform resamples to the device rate; a
  low-latency AAudio path will need an explicit resampler (core rate depends on
  console: DS 32768 Hz, 3DS 32728 Hz, Switch 48000 Hz).
- If `AudioTrack` creation/initialization fails (or `getMinBufferSize` returns
  an error), the host logs and continues muted rather than crashing. Pushes
  drop when the ring is full (turbo/paused); pause stops frame production and
  the ring drains.
- Untested: actual latency, underrun behavior, non-48 kHz device behavior, and
  AAudio migration.

## Input mapping

- `InputState.buttons` must use unified `dust_common.BTN_*` bits (table below),
  never the legacy DS register-order bits (`DsKey` in `frontend/android`).
  Bits are declared in `MainActivity.kt`:

  | Button | Bit | Button | Bit |
  | --- | --- | --- | --- |
  | A | `1<<0` | B | `1<<1` |
  | X | `1<<2` | Y | `1<<3` |
  | L | `1<<4` | R | `1<<5` |
  | ZL | `1<<6` | ZR | `1<<7` |
  | Up | `1<<8` | Down | `1<<9` |
  | Left | `1<<10` | Right | `1<<11` |
  | Start | `1<<12` | Select | `1<<13` |

- Keyboard (KeyEvent): `X`/`Z`/`S`/`A` = A/B/X/Y, `Q`/`W` = L/R,
  arrows = D-pad, `Enter`/`Space` = Start, `Tab` = Select (matches the desktop
  web shell's keyboard layout).
- Controller: Android gamepad key events `KEYCODE_BUTTON_A/B/X/Y` ->
  A/B/X/Y, `L1/R1` -> L/R, `L2/R2` -> ZL/ZR, `BUTTON_START/SELECT` ->
  Start/Select, `DPAD_*` -> D-pad. Analog sticks are read in
  `onGenericMotionEvent` (`SOURCE_JOYSTICK`, axes `X/Y/RX/RY`, 0.25 deadzone)
  and passed through as i16 `lx/ly/rx/ry`; DS ignores them, 3DS/Switch would
  use them. Gamepad labels use standard/web labels (not the Nintendo-position
  swap used by `frontend/android`). Analog-to-D-pad conversion is not
  implemented.
- Touchscreen: only the bottom DS screen region of the scaled `SurfaceView` is
  mapped; top-screen touches do not affect touch state. Screen coordinates map
  to 12-bit TSC range `x 0..4095`, `y 0..3071` (same convention as
  `packages/wasm/web/app.js`); `ACTION_UP`/`ACTION_CANCEL` release. Single
  pointer only; no virtual on-screen buttons. Note the existing
  `frontend/android` touch UI passes raw `0..255`/`0..191` while the DS core
  masks to 12 bits without rescaling, so the two Android frontends currently
  use different touch conventions; pick one contract before cross-host parity
  checks.

## Savestate / battery

- **Storage root**: all persistence is under the app-private
  `Context.filesDir` passed from `MainActivity` (`EmulatorHost(rom, filesDir,
  romName)`), never external storage or shared storage.
- **Savestates**: `EmulatorHost.saveState(slot)`, `loadState(slot)`, and
  `deleteState(slot)` validate `slot` in `0..9999` and run on the emulator
  thread. Slot `0` is the quick slot at `filesDir/states/quicksave.state`;
  numbered slots are `filesDir/states/slot-<N>.state`. Files hold the raw
  `DustCore.saveState()` bytes (DSSV v8, not the desktop `DSLS` slot envelope
  with PNG previews/metadata). Saves are written atomically via a `.tmp` file
  in the same directory plus `Files.move(..., ATOMIC_MOVE,
  REPLACE_EXISTING)`. `loadState` returns the path on success or a failed
  `Result` with the C ABI status/trap message; missing/empty files and
  malformed states fail without crashing.
- **Battery sidecar**: the battery path is derived from the ROM file name as
  `filesDir/<sanitized-rom-stem>.sav` for the bundled asset or `filesDir/game.sav`
  for `assets/game.nds`; the path is exposed as `EmulatorHost.batteryPath`.
  At startup the host reads `core.backupKind()`, calls `core.setBackup(kind)`
  for a non-`NONE` backup, then reads the `.sav` sidecar and restores it with
  `core.writeBattery(bytes)` only when its length matches
  `core.batterySize()` (a mismatched/corrupt sidecar is logged and ignored;
  the core starts from its initial `0xFF` backup). If no sidecar exists, the
  initial battery snapshot from `core.readBattery()` is used as the dirty
  baseline.
- **Autosave and exit**: while running, the emulator thread checks the battery
  every 60 frames (`BATTERY_AUTOSAVE_FRAMES`, matching desktop
  `BATTERY_AUTOSAVE_INTERVAL_FRAMES`), reads `core.readBattery()`, and writes
  only when the bytes differ from the last saved snapshot. `MainActivity`
  calls `EmulatorHost.flushBattery()` in `onPause()`, and `destroy()`/emulator
  thread exit performs a final flush before `DustCore.close()`. Every flush
  goes through the same app-private atomic temp-file + rename path
  (`out.fd.sync()`, then `Files.move` with `ATOMIC_MOVE`) and logs failures
  without throwing into the emulator loop. `setBackup`/`writeBattery` and
  battery reads happen only on the emulator thread under the task queue.
- **UI triggers**: volume-up triggers quick save (slot `0`), volume-down
  triggers quick load (slot `0`) (key repeats ignored, volume keys consumed);
  the top-left status `TextView` shows `Saved slot 0: quicksave.state`,
  `Loaded slot 0: quicksave.state`, or an error message. Existing touch,
  gamepad, key mapping, SurfaceView, and AudioTrack paths are unchanged.
- **Limitations**: Windows-style/odd ROM names are sanitized to
  `[A-Za-z0-9_-]` with other characters replaced by `_`; the bundled asset is
  always `game.sav` even if a directory is passed via the `rom` extra (only the
  file name is used); battery kinds are auto-detected by the core by reading the
  ROM game code at `0xC..0xF` and looking it up in the embedded `game_db`
  table (not a header-byte heuristic; unknown/homebrew and NAND titles yield
  `NONE`), so a sidecar alone cannot change the backup type; raw savestates are
  Android-local and not interoperable with desktop `DSLS` slot files; no
  save-slot browser/preview UI, delete UI trigger, or cloud backup. None of
  these storage paths, fsync/rename behavior, or lifecycle flushes have been
  verified on an Android device/emulator.

## Screenshots

- **Trigger**: the classic `Button` labelled `Shot` in the top-right overlay
  calls `MainActivity.captureScreenshot()`, which calls
  `EmulatorHost.captureScreenshot(): Result<String>`. The top-left status
  `TextView` shows `Screenshot: <path>` on success or `Screenshot failed: ...`
  on error. Volume quick save/load and touch/gamepad mappings are unchanged.
- **Storage path**: screenshots are written only under app-private
  `Context.filesDir/screenshots/` (`File(filesDir, "screenshots")`), with names
  `<sanitized-rom-stem>-<timestamp>.png` (for example
  `filesDir/screenshots/game-20261229-153045-123.png`). The ROM stem is the
  same sanitized `[A-Za-z0-9_-]` stem used for the battery sidecar (non-ASCII or
  punctuation becomes `_`, empty becomes `game`); the timestamp is
  `yyyyMMdd-HHmmss-SSS` local time. Files are written via the same atomic
  temp-file + `Files.move(..., ATOMIC_MOVE, REPLACE_EXISTING)` helper as saves;
  no external/shared storage or media-store permission is used.
- **Pipeline**: a `captureScreenshot()` request runs as an `EmulatorTask` on the
  emulator thread, which quickly copies the latest logical `IntArray`
  framebuffer (already converted from C ABI `0xAABBGGRR` to Android
  `0xAARRGGBB`) and reads width/height from the `NativeCore` framebuffer layout
  reported by `DustCore.framebufferLayout()` (not `SurfaceView` dimensions).
  PNG encoding and disk I/O run on the dedicated `dust-screenshot` background
  executor using `Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)`,
  `Bitmap.setPixels`, and `Bitmap.compress(Bitmap.CompressFormat.PNG, 100, ...)`;
  the emulator loop only waits for the brief copy, not the PNG encode. The
  caller waits up to `TASK_TIMEOUT_MS` for the background result. The captured
  image is the native stacked framebuffer at logical layout size (e.g.
  256x384 for DS), independent of the `SurfaceView` scale/letterbox, and is
  not affected by pause/rotation beyond the latest completed frame.
- **Limits / unverified**: screenshots are capture-only (no gallery/browser,
  share, or delete UI); repeated captures within the same millisecond overwrite
  each other; PNG encode cost/memory on large frames and on-device
  `Bitmap.compress` output, filesystem atomicity, status text overflow, and
  `captureScreenshot()` pause behavior are unverified without an Android build
  or device.

## Static checks (no Android SDK needed)

`check_static.py` is a python3-only static validation of this Android host
skeleton (manifest/Gradle consistency, `sourceSets` path resolution, Kotlin
`NativeCore`/`DustCore` call parity, JNI C header/export signatures, `BTN_*`
bits vs `packages/common/src/console_api.blood`, Kotlin lexer balance, README
cross-compile paths, persistence methods/paths and battery API symbols,
screenshot storage/Bitmap/PNG/filename-safety triggers, forbidden legacy
`DsKey` references, and Android resources (every `res/` XML parses, manifest
`@style`/`@string`/`@mipmap` references resolve, Dust palette values,
framework `Theme.Material.NoActionBar` parent/fullscreen items, vector
pathData/fill validation, and adaptive-icon background/foreground links):

```bash
cd experiments/blood-dust
python3 platform/android/check_static.py
# or from the repo root:
python3 experiments/blood-dust/platform/android/check_static.py
```

It exits 0 with `PASS:` summary lines, or non-zero with `FAIL:` details; use
`--help` for usage. It needs no Android SDK/NDK/Gradle/Kotlin compiler.

## Verification

From `experiments/blood-dust/`:

```bash
tools/verify_android.sh              # full offline check
tools/verify_android.sh --skip-build # reuse existing target/ C ABI artifacts
tools/verify_android.sh --help
python3 platform/android/check_static.py
```

- `tools/verify_android.sh` auto-builds the C ABI (`target/libdust_blood_core.so`
  and `target/dust_core.h`) when missing, compiles and runs the JNI host stub
  via `packages/android_jni/build_test.sh`, runs the 12 static groups in
  `platform/android/check_static.py`, and checks `build_apk.sh` syntax,
  `--help`, and `--check` preflight (`SKIP` on `--check` when Android
  SDK/NDK/JDK/Gradle are missing). It ends with `RESULT: PASS` (exit 0) or
  `RESULT: FAIL` (exit 1).
- `--skip-build` requires existing `target/libdust_blood_core.so` and
  `target/dust_core.h` but still compiles and runs the JNI host stub.
- `platform/android/check_static.py` can also be invoked directly (see Static
  checks above).
- Verification is static checks, JNI host stubs, and optional `build_apk.sh`
  preflight validation only: no Android SDK/NDK/Gradle build, real APK build,
  or device/emulator run (real APK still unverified).

## Untested gaps (no Android SDK/NDK/Gradle/Kotlin compiler here)

- No arm64 cross-compile of `libdust_blood_core.so` or `libdust_jni.so`, no
  `llvm-readelf`/link check, no APK build, no Kotlin compilation, and no
  emulator/device run. `build_apk.sh` was not run against real Android
  tools: `--check` reports `MISSING_PREREQUISITES` because NDK, JDK, Gradle
  and Android SDK are absent here, and only synthetic fake-tool fixtures
  (READY, negative prerelease/suffix, and a fake `--build --out-dir` flow)
  were tried. No real APK was built or installed here. A pinned `blood`
  `0.0.26` toolchain exists outside PATH (the script still requires `0.0.26`;
  older `blood` builds fail the version check); and
  `frontend/android/rust/build_blood_android.sh --check` reports
  `MISSING_NDK_SYSROOT` in this environment.
- The Gradle/Kotlin files are syntax/consistency-reviewed only; AGP/Kotlin
  plugin resolution, `sourceSets` path behavior, Kotlin compilation, and
  AAPT2 resource compilation/linking (`@style/AppTheme`, vector path
  rendering, adaptive icon/roundIcon resolution and launcher appearance on
  devices) are unverified.
- On-device JNI load order, `threadEnter`/`threadLeave` behavior, surface
  recreation/pause/resume, `lockCanvas` performance, frame pacing, input
  mapping, touch coordinate accuracy, and `AudioTrack` output/latency are
  unverified.
- Only DS 256x192+256x192 stacked layout is supported by the host UI; 3DS and
  Switch console selection/rendering, file picker, virtual controls,
  save-slot browser/preview, HUD/stats, and accessibility are not implemented.
- Persistence is static-only verified: app-private `filesDir/states/*.state`
  and `filesDir/<rom-stem>.sav` paths, battery restore/autosave/pause/destroy
  flush, atomic temp+rename, and status overlay have not run on a device;
  Kotlin `Result` returns, `java.nio.file.Files.move(ATOMIC_MOVE)`, and
  `TextView` overlay behavior are unverified without a Kotlin/Android build.
- Screenshot capture is static-only verified: `filesDir/screenshots/` PNG
  output, framebuffer copy/encode threading, sanitized filename, and the
  overlay `Shot` button have not run on a device; `Bitmap.createBitmap`/
  `compress(PNG)` output, background executor lifecycle, and status text
  behavior are unverified without an Android build/device.
- No `x86_64` ABI (emulator images) support: Blood Android support is
  `android-arm64` cdylib only.
