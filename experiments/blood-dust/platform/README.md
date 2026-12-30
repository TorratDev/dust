# Dust Blood UI packaging templates

Source templates used by `experiments/blood-dust/tools/package_desktop_ui.sh`
to assemble redistributable desktop packages. The script renders these files
and copies the release binary and Dust `LICENSE`; no packaging code is copied
from Switchblade (Switchblade is only an architectural reference).

## Layout

- `linux/` — working Linux x86_64 templates: `.desktop` entry, scalable SVG
  icon, README template (`@@VERSION@@` placeholder), third-party notices and
  optional `install.sh` installer.
- `macos/` — macOS `.app` bundle templates (`Info.plist`, `PACKAGE-README.md`,
  icon, notices) and `package.sh` (builds/stages the bundle, optional
  codesign/notarize hooks, zip/dmg); statically checked only, not built or run
  on macOS here.
- `windows/` — Windows portable package templates (`PACKAGE-README.md`,
  notices), `package.ps1` (builds/stages and zips the folder) and optional NSIS
  `installer.nsi`; statically checked only, not built or run on Windows here.
- `android/` — F4 arm64-v8a host skeleton (not a desktop package) with
  `build_apk.sh` (`--help`, read-only `--check`, `--build [--out-dir]`):
  validates Blood 0.0.26, JDK 17+, Gradle 8.9+, SDK platform 35/build-tools
  35.0.0 and NDK API 28, stages `libdust_blood_core.so`/`libdust_jni.so` into
  `app/src/main/jniLibs/` (ignored by `.gitignore`), then runs Gradle;
  `app/build/`, `.gradle/` and `local.properties` are ignored too. Not built
  or tested here (no Android SDK/NDK/JDK/Gradle).

## Linux usage

```bash
cd experiments/blood-dust
tools/package_desktop_ui.sh --version 0.1.0
tools/package_desktop_ui.sh --skip-build --version 0.1.0 --out-dir target/dist
# --no-build is an alias for --skip-build
```

Outputs `target/dist/dust-blood-ui-<version>-linux-x86_64/` and
`target/dist/dust-blood-ui-<version>-linux-x86_64.tar.gz`. Archive entries are
sorted with normalized ownership; set `SOURCE_DATE_EPOCH` to also fix tar
member mtimes and suppress the gzip timestamp.

Runtime dependency `libwgpu_native.so` (wgpu-native v29) is intentionally not
bundled; the generated package README documents `LD_LIBRARY_PATH`/`RUNPATH`
loader behavior and how to install it. The package includes Dust's GPL-3.0
`LICENSE` and `THIRD-PARTY-NOTICES.md` with the Blood MIT license notice.

## Cross-platform notes

The official Blood `ui` host supports Linux, macOS and Windows. Linux packaging
is implemented and verified in this repository, using wgpu-native v29 and
requiring the `libwgpu_native.so` runtime dependency. macOS hosts use the
AppKit/Metal/CoreText system frameworks, and Windows hosts use the
Win32/D3D12/DirectWrite system libraries; neither needs wgpu-native. macOS and
Windows have packaging scripts and templates (see
`platform/macos/README.md` and `platform/windows/README.md`), statically checked
on Linux, but building them needs native host builds of `dust_desktop_ui.main`
and neither package was built or run on macOS/Windows here. The Android
skeleton in `platform/android/` is a non-desktop
target whose Gradle APK build is likewise unverified here; its host-side
checks are documented in `platform/android/README.md`.

## Static checks

From `experiments/blood-dust`:

```bash
python3 platform/check_packaging_static.py
```

Offline validator for the Linux/macOS/Windows templates: required files, shell
syntax (`bash -n` when present), plist/SVG XML parsing, Linux `.desktop` keys,
Windows script/NSIS tokens, placeholders, hardcoded host paths, executable bits
and cross-platform limitation notes. It does not build or run any package and
does not cover `platform/android/` (see `platform/android/check_static.py` and
`tools/verify_android.sh`).
