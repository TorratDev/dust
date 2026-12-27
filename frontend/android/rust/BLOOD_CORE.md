# Optional Blood Core Backend (`blood-core`)

The default Android crate configuration remains pinned to `ndk` `api-level-26` (Android 8.0) so existing APK CI workflows stay untouched (`frontend/android/rust/Cargo.toml` and `frontend/android/app/build.gradle.kts` keep `minSdk = 26`).

## Blood `0.0.23` Cross-Compilation Capabilities & Limitations

Probed directly from `blood 0.0.23 (#304e45c1)` (`blood build --help` and `--target` probes):

- **CLI syntax:**
  ```text
  blood build [ENTRY] [-o OUT] [--dev | --release]
    [--emit exe|dylib|cdylib|staticlib|ir]
    [--opt 0|1|2|3|s|z] [--lto off|thin|full]
    [--pgo off|generate[=DIR]|use=PATH]
    [--asan | --tsan | --ubsan] [--symbols]
    [--emit-header PATH] [--rt-prefix NAME] [--state-type TYPE]
    [--target TRIPLE]
  ```
- **Supported `--target` names:**
  `macos-arm64`, `macos-x64`, `linux-x64`, `linux-arm64`, `windows-x64`, `windows-arm64`, `wasm32-unknown`, `wasm32-wasi`, `ios-arm64`, `ios-sim-arm64`, `maccatalyst-arm64`, `tvos-arm64`, `tvos-sim-arm64`, `visionos-arm64`, `visionos-sim-arm64`, `watchos-arm64`, `watchos-sim-arm64`, `android-arm64` (or an LLVM triple such as `x86_64-unknown-linux-musl`).
- **Android (`arm64-v8a`):**
  - `--target android-arm64` (also accepted as `aarch64-linux-android`, `aarch64-linux-android28`, and `aarch64-unknown-linux-android28`) resolves to `aarch64-unknown-linux-android28` (`minSdk 28` / Android 9+).
  - `--emit cdylib` is supported and requires a complete Android NDK (`clang`, `ld.lld`, `sysroot/usr/include`, and API 28 `crtbegin_so.o`) supplied via `ANDROID_NDK_HOME`, `ANDROID_HOME`, or `BLOOD_CC`.
  - `--emit staticlib` is **not** supported on Android (`--staticlib is supported for arm64 Apple and Linux ELF targets only; 'aarch64-unknown-linux-android28' is not supported`).
- **Android ABI limitations in `blood 0.0.23`:**
  - `x86_64` Android (`android-x64`, `x86_64-linux-android`, `x86_64-unknown-linux-android`, `x86_64-unknown-linux-android28`) and `armeabi-v7a` (`armv7-linux-androideabi`) are rejected with `error: unrecognized target`.
  - On non-Windows hosts, `--target windows-x64 --emit cdylib` compiles through codegen and stops at `lld-link` unless Windows CRT/SDK import libraries (`kernel32.lib`, `synchronization.lib`, `bcrypt.lib`, `ws2_32.lib`, `legacy_stdio_definitions.lib`, `msvcrt.lib`, `ucrt.lib`, `vcruntime.lib`) are available.
  - On x86_64 Linux without an arm64 sysroot, `--target linux-arm64 --emit cdylib` stops at `ld.lld` missing `crti.o`, `crtbeginS.o`, and target libc/libgcc.

## Android Integration & `build_blood_android.sh`

- **Minimum SDK:** `minSdk 28` / `api-level-28` (Android 9+) is required when bundling Blood-compiled native libraries (`libdust_blood_core.so`), while default CI builds remain on `api-level-26`.
- **Feature gate:** Enable `--features blood-core` when building `dust-android` (not enabled by default).
- **Runtime path:** Package `libdust_blood_core.so` in `frontend/android/app/src/main/jniLibs/<abi>/libdust_blood_core.so` and set `DUST_BLOOD_CORE_LIB` to its absolute path (or pass the path directly to `emu_api::BloodLib::load`).

Use `frontend/android/rust/build_blood_android.sh` to validate or build `dust_cabi`:

```bash
# Dry-run check (validates workspace, blood, dust_cabi, and NDK env vars;
# prints the exact cross-compile command plan and exits 0 reporting READY
# or MISSING_NDK_SYSROOT).
frontend/android/rust/build_blood_android.sh --check

# Real NDK build (requires ANDROID_NDK_HOME or NDK_HOME with API 28+ sysroot).
ANDROID_NDK_HOME=/path/to/android-ndk-r27 \
  frontend/android/rust/build_blood_android.sh
```

The script selects the host prebuilt LLVM toolchain under `$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/<host>/bin/`, checks `aarch64-linux-android28-clang` (or `x86_64-linux-android28-clang` when inspecting `--abi x86_64`), `ld.lld`, `sysroot/usr/include`, and API 28 `crtbegin_so.o`, then runs:

```bash
ANDROID_NDK_HOME="$ANDROID_NDK_HOME" \
BLOOD_CC="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/<host>/bin/aarch64-linux-android28-clang" \
blood build packages/cabi --emit cdylib --release --target android-arm64 \
  -o frontend/android/app/src/main/jniLibs/arm64-v8a/libdust_blood_core.so
```

Note: passing `--abi x86_64` checks `x86_64-linux-android28-clang` readiness, and exits with a clear error in real build mode because `blood 0.0.23` currently only recognizes `android-arm64`.

## Windows Dynamic Loader (`LoadLibraryW`)

`common/emu-api/src/blood.rs` supports dynamic loading of `dust_blood_core.dll` on Windows under `#[cfg(windows)]` with **zero external crate dependencies**:

- Declares `#[link(name = "kernel32")] extern "system"` bindings for `LoadLibraryW`, `GetProcAddress`, `FreeLibrary`, and `GetLastError`.
- Encodes paths to NUL-terminated UTF-16 via `encode_wide_nul(&Path)` (rejecting interior NUL code units before calling `LoadLibraryW`).
- Reuses the exact same process-lifetime `OnceLock<Mutex<HashMap<String, Arc<BloodSymbols>>>>` cache and `resolve_symbols` loader logic shared with Unix (`dlopen`/`dlsym`/`dlclose`).
- Preserves the same TLS-lifetime invariant: `FreeLibrary` is **never** called after a successful load so Blood runtime TLS destructors stay mapped for the lifetime of the process; it is only called on missing-symbol or ABI-mismatch errors before any Blood runtime allocation occurs.
- Targets outside `unix` and `windows` return `CoreError::Unsupported(...)`.
