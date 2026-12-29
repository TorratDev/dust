# android_jni — thin Android JNI/Kotlin bridge over Dust C ABI

New F4 Android spike package. It only adds a thin JNI marshalling layer over
`experiments/blood-dust/target/libdust_blood_core.so` (`target/dust_core.h`,
generated from `packages/cabi/src/lib.blood`). No emulator logic, surface,
thread loop, or audio output lives here. No other repo files are changed.

## Files

- `c/dust_jni.h` / `c/dust_jni.c` — JNI exports for
  `com.torratdev.dust.NativeCore` (Kotlin `object`). Each symbol forwards
  directly to a `dust_core_*` C ABI function.
- `kotlin/NativeCore.kt` — pure Kotlin binding (`package com.torratdev.dust`),
  no Android imports: `NativeCore` external declarations + constants,
  `InputState`, `ScreenLayout`, and AutoCloseable `DustCore` wrapper with
  savestate (`ByteArray`), memory, battery, layout, and audio helpers.
- `tests/jni_stub.h` / `tests/jni_stub.c` — minimal host `jni.h` stand-in
  (types, array/string helpers, function table) used only by the smoke test.
- `tests/test_jni_stub.c` — drives the exported
  `Java_com_torratdev_dust_NativeCore_*` functions against the real
  `target/libdust_blood_core.so` using `target/roms/homebrew_ds.nds` when
  present (otherwise a synthetic minimal NDS ROM).
- `build_test.sh` — builds `libdust_blood_core.so` via Blood only if missing,
  compiles the stub test with `cc -std=c11 -O2 -Wall -Wextra -Werror`, and runs
  it. Output goes to `build/test_jni_stub` (not committed; remove or leave
  untracked as desired).

## API mapping

| JNI (`NativeCore`) | C ABI (`dust_core.h`) |
| --- | --- |
| `nativeAbiVersion()` | `dust_core_abi_version()` |
| `nativeCreate(consoleKind, rom)` | `dust_core_create(consoleKind, rom)` |
| `nativeDestroy(handle)` | `dust_core_destroy(handle)` |
| `nativeFramebufferLayout(handle, out[5])` | `dust_core_screen_layout(handle, out, 5)` |
| `nativeFramebufferSize(handle)` | computed from `dust_core_screen_layout` (`top + bottom if screens >= 2`) |
| `nativeSetInput(handle, buttons, lx, ly, rx, ry, touchDown, touchX, touchY)` | `dust_core_set_input(...)` |
| `nativeRunFrame(handle, fbOut, audioOut)` | `dust_core_run_frame(handle, fb, fbLen, audio, audioLen)` |
| `nativeReset(handle)` | `dust_core_reset(handle)` |
| `nativeReadMemory / nativeWriteMemory` | `dust_core_read_memory / dust_core_write_memory` |
| `nativeSaveState(handle) -> ByteArray?` | two-phase `dust_core_save_state` |
| `nativeLoadState(handle, bytes)` | `dust_core_load_state` |
| `nativeSetBackup / nativeBackupKind / nativeBatterySize / nativeBatteryRead / nativeBatteryWrite` | matching `dust_core_*` battery exports |
| `nativeAudioSampleRate / nativeAudioChannels / nativeAudioSampleCount / nativeReadAudio` | matching `dust_core_audio_*` / `dust_core_read_audio` exports |
| `nativeThreadEnter / nativeThreadLeave` | `blood_thread_enter / blood_thread_leave` |
| `nativeLastTrapCode / nativeLastTrapMessage` | `blood_last_trap_code / blood_last_trap_msg` |

Framebuffer note: the C ABI has no standalone cached-framebuffer read export.
`dust_core_run_frame` writes pixels into the caller's `fb_out` buffer, so the
JNI layer fills the supplied `IntArray` in `nativeRunFrame`; there is no
separate `nativeCopyFramebuffer` that would avoid advancing a frame. Pixels are
packed RGBA8 as `0xAABBGGRR` in little-endian bytes.

## Host smoke test

From `experiments/blood-dust/`:

```bash
packages/android_jni/build_test.sh
```

Expected tail: `ALL JNI STUB TESTS PASSED`. This test compiles the JNI C shim
against the stub `jni.h` and links the host `x86_64` `libdust_blood_core.so`.
It verifies create/destroy, layout/size, input, frame + audio read, memory
read/write, savestate roundtrip/truncation, battery backup read/write/state,
invalid handles, and thread enter/leave.

## Android integration notes

- **Library load order**: put `libdust_blood_core.so` and `libdust_jni.so` (or
  compile `c/dust_jni.c`/`c/dust_jni.h` into the existing app native library)
  into `jniLibs/arm64-v8a/`. In the host activity/emulator thread startup:
  ```kotlin
  System.loadLibrary("dust_blood_core")
  System.loadLibrary("dust_jni") // or the app library exporting the JNI symbols
  ```
  Do **not** `dlclose`/unload a successfully loaded Blood library; Blood's
  thread-local teardown is not unload-safe. Keep it for process lifetime.
- **Thread rules**: create one dedicated emulator thread; call
  `NativeCore.threadEnter()` (or `nativeThreadEnter`) once on that thread
  before any other Blood/JNI call and `threadLeave()` before it exits. Run all
  calls for a given handle serially on that thread; no concurrent JNI calls on
  the same handle. Never call a handle after `DustCore.close()`.
- **Core build (arm64, API 28+; Blood 0.0.26 supports only `android-arm64`
  cdylib)**: needs an NDK (not available on this machine):
  ```bash
  export BLOOD_TOOLCHAIN=local
  export BLOOD_CC="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang"
  blood build dust_cabi --release --opt 3 --lto full --emit cdylib \
    --emit-header target/dust_core.h --target android-arm64 \
    -o ../../frontend/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so
  ```
  (Run from `experiments/blood-dust/`; adjust the output path to the staged
  `jniLibs` directory.)
- **JNI bridge build (arm64, API 28+)**: compile `c/dust_jni.c` with the NDK
  clang and link against the staged `libdust_blood_core.so` (ensure both
  `.so` files end up in `jniLibs/arm64-v8a/`):
  ```bash
  "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang" \
    -std=c11 -O2 -fPIC -shared -Wall -Wextra -Werror \
    -I target -I c c/dust_jni.c \
    -L <dir containing libdust_blood_core.so> \
    -Wl,-soname,libdust_jni.so \
    -ldust_blood_core -o libdust_jni.so
  ```
  If linking into the app's existing native library instead, add
  `c/dust_jni.c` to its CMake/ndk-build sources and include `target` and `c`.
- **Audio**: call `runFrame(fb, audioScratch)` on the emulator thread, then
  read `audioSampleRate()` (32768/32728/48000 Hz by console), `audioChannels()`
  (2), `audioSampleCount()` and `readAudio(out)` (interleaved i16 stereo) from
  an AAudio/Oboe output puller; resample in the output host if the device rate
  differs, as the web shell does. No audio callback/thread is created here.
- **Input**: `InputState.buttons` must use `dust_common.BTN_*` unified bits
  (not the legacy DS register-order `DsKey` bits); `touchX/touchY` are passed
  through raw to `dust_core_set_input` — choose one touch coordinate
  convention in the host UI. The host owns UI/surface/renderer integration.
- **Savestate/battery**: `DustCore.saveState()` returns a `ByteArray` (or
  throws), `loadState(bytes)` returns C ABI status; `readBattery()` returns
  battery bytes (empty for `BACKUP_NONE`) or null on failure; `writeBattery`
  requires the exact battery size from `batterySize()`.

## Limits / not verified here

- No Android NDK in this environment: arm64 cross-compilation of both
  `libdust_blood_core.so` and `libdust_jni.so`, Android linker load order, and
  on-device JNI/AAudio/Surface integration are **not** verified. The host stub
  test only validates host x86_64 marshalling against the real C ABI `.so`.
- `kotlinc` is not used by the test harness, so `kotlin/NativeCore.kt` was not
  compiled here; signatures are kept 1:1 with `c/dust_jni.h`.
- `JNI_OnLoad`/JNI version negotiation and Java exception throwing are not
  implemented/needed: errors use C ABI return codes plus `lastTrapCode`/
  `lastTrapMessage`.
