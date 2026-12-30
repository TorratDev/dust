# macOS packaging templates (not tested on macOS here)

Templates and packaging script for a native macOS `Dust Blood UI.app` bundle.
The official Blood `ui` package supports macOS with an AppKit/Metal host; this
repository's automated packaging verification still runs on Linux only, so the
script below has been statically checked (`bash -n`, plist XML parsing) but not
executed on macOS. `PACKAGE-README.md` documents the current desktop_ui CLI and
interactive features (DS/3DS/Switch, Hub, saves, screenshots, diagnostics).

## Files

- `Info.plist` — bundle template (`@@VERSION@@` replaced by `package.sh`):
  bundle id `com.torratdev.dust.bloodui`, executable `dust-desktop-ui`,
  `LSMinimumSystemVersion` 15.0, `NSHighResolutionCapable`, and document types
  for `.nds`/`.3dsx`/`.nro` (metadata only; see limitations).
- `package.sh` — builds `dust_desktop_ui.main`, stages
  `Dust Blood UI.app/Contents/{MacOS/dust-desktop-ui,Info.plist,Resources/...}`,
  optionally signs/notarizes, and creates `.zip` plus `.dmg` when `hdiutil` is
  available.
- `PACKAGE-README.md` — end-user README template rendered into
  `Contents/Resources/README.md` (`@@VERSION@@`, `@@ARCH@@` placeholders).
- `THIRD-PARTY-NOTICES.md` — notices copied into `Contents/Resources/`.
- `dust-blood-ui.svg` — icon artwork copied into `Contents/Resources/`; an
  `.icns` is optional (see below).

## Host prerequisites

From the official `pkg/ui` README and Blood target docs:

- macOS with **Xcode Command Line Tools 16.3 or newer** (the `ui` host compiles
  Objective-C `.m` sources with `-std=c23 -fobjc-arc` and links Metal shaders
  through the system toolchain).
- Blood **0.0.26** (workspace pin) on `PATH`, or set `BLOOD_BIN=/path/to/blood`.
  `BLOOD_TOOLCHAIN` defaults to `local` in the script.
- macOS 15.0 is Blood's deployment floor
  (`MACOSX_DEPLOYMENT_TARGET` defaults to it); `Info.plist` matches that.
- Native architecture only: the build targets the host Mac (`macos-arm64` on
  Apple silicon, `macos-x64` on Intel). There is no universal-binary step.

The official `ui` macOS host links these system frameworks and **no**
`wgpu-native` dylib (unlike the Linux host): AppKit, Metal, QuartzCore,
CoreText, CoreGraphics, ImageIO, UniformTypeIdentifiers, Carbon, CoreVideo,
IOSurface.

**Platform helpers:** `desktop_audio` and `desktop_gamepad` now select portable
null C backends on macOS (`c/desktop_audio_null.c`, `c/gamepad_null.c`) instead
of the Linux ALSA/evdev helpers, so they can compile/check without Linux
libraries. Audio open returns an error and the UI stays muted; gamepad open
succeeds with no devices. `desktop_presence_ipc` uses the POSIX UDS
`c/discord_ipc.c` on macOS (Windows uses a null shim), and `desktop_dialogs`
falls back to `std.os.target` when `OS`/`OSTYPE` are unset. No sound or gamepad
support is available on macOS until native CoreAudio/gamepad backends are
added; real macOS compile/runtime is still unverified here. `--no-audio` and
`--no-gamepad` remain available at runtime.

## Build and package

From `experiments/blood-dust/` on a macOS host:

```bash
./platform/macos/package.sh --version 0.1.0
# reuse an existing target/dust-desktop-ui:
./platform/macos/package.sh --skip-build --version 0.1.0 --out-dir target/dist
```

The build command is:

```bash
blood build dust_desktop_ui.main --release --opt 3 --lto full -o target/dust-desktop-ui
```

Outputs (under `target/dist/` by default, architecture from `uname -m`):

- `dust-blood-ui-<version>-macos-<arch>/Dust Blood UI.app`
- `dust-blood-ui-<version>-macos-<arch>.zip` (`ditto`, fallback `zip`)
- `dust-blood-ui-<version>-macos-<arch>.dmg` (when `hdiutil` is available)

Run directly:

```bash
"target/dist/dust-blood-ui-0.1.0-macos-arm64/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" --rom game.nds
open "target/dist/dust-blood-ui-0.1.0-macos-arm64/Dust Blood UI.app" --args --rom game.nds
```

Smoke test (headless, no window):

```bash
"target/dist/dust-blood-ui-0.1.0-macos-arm64/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" \
  --rom game.nds --headless-frames 30
```

## Optional icon

`Info.plist` references `AppIcon.icns`. `package.sh` copies one if you place it
at `platform/macos/AppIcon.icns` or set `MACOS_ICON_ICNS=/path/to/AppIcon.icns`;
otherwise it removes the `CFBundleIconFile` key from the staged plist and still
ships `Resources/dust-blood-ui.svg`. No `.icns` is committed here.

## Code signing and notarization hooks

Both are optional environment variables; the script skips them when unset.

```bash
export CODESIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)"
export CODESIGN_ENTITLEMENTS=/path/to/entitlements.plist   # optional
export NOTARIZE_PROFILE="notarytool-keychain-profile"      # optional
./platform/macos/package.sh --version 0.1.0
```

- With `CODESIGN_IDENTITY`, `codesign --force --timestamp --options runtime`
  signs the app and `codesign --verify --deep --strict` checks it.
- With `NOTARIZE_PROFILE` (requires `CODESIGN_IDENTITY`), `xcrun notarytool
  submit --keychain-profile ... --wait` runs and `xcrun stapler staple` staples
  the dmg. If `hdiutil` is unavailable, the zip is submitted and cannot be
  stapled.
- Without signing, distribute to testers with instructions to remove the
  quarantine flag: `xattr -dr com.apple.quarantine "Dust Blood UI.app"`.

## Limitations

- **Not built or tested on macOS in this environment** (Linux host, no Docker
  macOS runner). Only static checks (`bash -n`, XML parse of `Info.plist`,
  placeholder/path inspection) were run.
- The Blood `ui` macOS host uses Metal; there is no `libwgpu_native.dylib`
  dependency to stage.
- **Audio/gamepad are null stubs on macOS:** `desktop_audio`
  (`c/desktop_audio_null.c`) fails to open and leaves the UI muted, and
  `desktop_gamepad` (`c/gamepad_null.c`) opens with no devices. This allows a
  macOS build/typecheck path but provides no sound or gamepad until native
  CoreAudio/gamepad backends exist. Real macOS compilation and runtime behavior
  have not been verified in this environment.
- `CFBundleDocumentTypes` entries for `.nds`/`.3dsx`/`.nro` are launch-services
  metadata. The app parses `--rom <path>` and `--console auto|ds|3ds|switch`;
  Finder double-click document-open events are not confirmed to reach the CLI.
  DS, 3DS and Switch are supported by the CLI: DS has interactive
  Hub/saves/debug/firmware/log/audio/battery-sidecar support, while 3DS and
  Switch use the software renderer for headless/benchmark and interactive runs
  with input, F5/F9 quick save/load, screenshots, `--log`, `--diagnostics`,
  quit, startup config loading with keyboard overrides, the same interactive
  audio path at the core sample rate (DS 32768, 3DS 32728, Switch 48000 Hz; DS
  DC/gain adjust is DS-only; muted on macOS because the null audio backend
  fails open), and the Hub overlay (Hub/recents, Settings, managed saves,
  Log, Firmware; emulation and audio pause while the Hub is open, Log text input
  does not trigger emulator hotkeys, and managed saves infer the console from
  the seeded active ROM recent). Debug views and LaunchRom/ROM switching remain
  DS-only (`launch_supported=false` disables the Launch button and makes
  `LaunchRom` a logged no-op in console sessions).
- F12 screenshots (`--screenshot-dir`), `--diagnostics <path>`, `--log <path>`,
  `--config <path>`, `--no-audio` and `--no-gamepad` are implemented by the
  current CLI; their macOS runtime behavior is included in the untested status
  above.
- No `.icns` is committed; the bundle falls back to no `CFBundleIconFile`.
- Builds are single-architecture; no universal/fat binary or App Store
  sandboxing/entitlements are provided.
