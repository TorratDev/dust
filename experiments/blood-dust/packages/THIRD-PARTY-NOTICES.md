# Third-party notices — Blood Dust packages

This is a summary of third-party components used by the Blood-first desktop
packages under `experiments/blood-dust/packages/`. It is not legal advice; verify
exact versions, license texts and packaging requirements with upstream and your
distribution before redistributing binaries.

## Project license

Dust is licensed under the GNU General Public License, version 3. The full text
is in the repository root `LICENSE`.

## Blood toolchain and first-party packages

The desktop UI is built with the official Blood `0.0.26` compiler/runtime and
the first-party Blood `ui` and `ui.tokens` packages, plus their pinned packages
(`abi`, `color`, `gpu`, `motion`, `ui.authority`, `ui.doc`, `ui.handoff`,
`ui.render_plan`). Blood is distributed under the MIT License
(Copyright (c) 2026 Anomaly); the full MIT text is reproduced in the platform
notices under `experiments/blood-dust/platform/*/THIRD-PARTY-NOTICES.md`.

These packages are **not vendored** in this repository (`vendor/` is absent).
`experiments/blood-dust/package.lock` pins them to Blood tag `v0.0.26`, commit
`5e39bf1df33b6f948a10ad29dc8060682bf0233d`; the Blood package manager downloads
them into its cache (for example `~/.cache/blood/v1/pkgs/...`).

The official Blood `ui` Linux host also carries `wayland-scanner`-generated
protocol bindings (MIT-licensed, Copyright Chromium Authors / Simon Ser) for
xdg-shell, xdg-decoration-unstable-v1 and cursor-shape-v1. They are part of the
official `ui` package download, not separate Dust code.

## Runtime dependencies by platform

These dependencies are supplied by the host system or distribution and are
**not bundled** in Dust packages; they remain under their own licenses.

### Linux

- `libwgpu_native.so` from **wgpu-native v29** (MIT/Apache-2.0), dynamically
  linked by the official Blood `ui` host. Install it separately or provide it on
  `LD_LIBRARY_PATH`.
- A **Vulkan** loader and driver (for example Mesa/lavapipe or a vendor driver)
  for wgpu-native.
- Official Blood `ui` Linux host libraries when present: **Wayland client**,
  **XCB / xcb-randr**, **xkbcommon**, **FreeType**, **HarfBuzz**, **Fontconfig**
  and **libdbus-1** (AT-SPI accessibility).
- `desktop_audio` links **ALSA** (`libasound`) and pthread.
- The legacy `packages/desktop` fallback links **SDL2**; the active
  `desktop_ui` application does not.
- `desktop_gpu` / `desktop_gpu_integration` build-time spikes require
  wgpu-native v29 headers and library from a local prefix; they are not bundled.

### macOS

The official Blood `ui` macOS host links only macOS system frameworks: AppKit,
Metal, QuartzCore, CoreText, CoreGraphics, ImageIO, UniformTypeIdentifiers,
Carbon, CoreVideo and IOSurface. It does not use wgpu-native. The macOS packaging
templates are not built or tested in this environment.

### Windows

The official Blood `ui` Windows host links only Windows system libraries:
`d3d12`, `dxgi`, `dwrite`, `dcomp`, `dwmapi`, `imm32`, `ole32`, `oleaut32`,
`dxguid`, `user32` and `gdi32`, plus the Windows UCRT. It does not use
wgpu-native. The Windows packaging templates are not built or tested in this
environment.

### Android / JNI

The Android host skeleton uses Android framework APIs (minSdk 28, compile/target
35), the Kotlin standard library and JNI headers through the Android Gradle
Plugin `8.7.3` and Kotlin Android plugin `2.0.21`. It adds no AndroidX/Compose
or other third-party runtime libraries. Gradle, the Android SDK/NDK, JDK and
Kotlin plugin are build-time tools downloaded from their respective
repositories, not vendored in this repository. The JNI C shim only marshals to
Dust's own C ABI and the JNI headers supplied by the JDK/Android toolchain.

## Tools and tests

- **Blood 0.0.26** compiler/runtime (MIT) for builds and tests.
- **Python 3 standard library only** for scripts and tests; no pip requirements
  or third-party Python packages.
- **Node.js 22 built-in modules only** (`node:fs`, `node:path`,
  `node:perf_hooks`) for WASM E2E scripts; no npm dependencies.
- C builds and tests use Clang/LLVM/linker, pkg-config, ar/nm, libc/libm/pthread
  and standard shell/coreutils/tar/gzip tools.
- Windowed/interactive smokes use Xvfb/xvfb-run, xdotool and Mesa Vulkan drivers
  when available.
- The optional legacy Rust comparison benchmark under `rust-bench/` uses local
  path crates from the repository's Rust workspace plus external crates pinned
  by the repository `Cargo.lock`; it is not part of the Blood desktop UI build or
  runtime. Those crates are not vendored here.

## Vendoring and Switchblade

No code is copied or vendored from Switchblade. Switchblade is cited only as
architectural inspiration in documentation; `experiments/blood-dust/vendor` does
not exist and no Switchblade source is present in this repository.

Only the Blood package downloads pinned in `package.lock` (and legacy Rust
crates pinned in `Cargo.lock` for the optional benchmark) are resolved by their
respective package managers; none are checked into this repository. When
packaging binaries, check the exact licenses and required notices of all
dynamically linked or bundled system libraries with the target distribution.
