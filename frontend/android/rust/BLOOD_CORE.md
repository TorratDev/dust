# Optional Blood Core Backend on Android (`blood-core`)

The default Android crate configuration remains pinned to `ndk` `api-level-26` (Android 8.0) so existing APK CI workflows stay untouched.

To test the optional Blood C11 ABI backend (`libdust_blood_core.so`) on Android:

- **Minimum SDK:** `minSdk 28` / `api-level-28` (Android 9+) is recommended when bundling Blood-compiled native libraries and runtime hooks.
- **Feature gate:** Enable `--features blood-core` when building `dust-android` (not enabled by default).
- **Runtime path:** Package `libdust_blood_core.so` in `jniLibs/<abi>/` and set `DUST_BLOOD_CORE_LIB` to its absolute path (or pass the path directly to `emu_api::BloodLib::load`).
- **Caveat:** Blood `0.0.23` ships glibc/musl Linux staticlibs and cdylibs; Android NDK cross-compilation of `dust_cabi` requires an Android sysroot and linker validation before shipping an APK.
