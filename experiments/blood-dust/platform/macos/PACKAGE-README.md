# Dust Blood UI @@VERSION@@ — macOS @@ARCH@@

`dust-desktop-ui` is the Blood UI desktop frontend for Dust, with Nintendo DS,
3DS and Switch ROM support. Nintendo DS interactive mode provides the Hub,
settings, saves, debug/firmware/log views and battery saves (audio playback
requires a native audio backend, which macOS does not have yet); 3DS and
Switch support headless/benchmark runs plus an interactive window (input,
F5/F9 quick save/load, screenshots, quit, startup config loading with keyboard
overrides, interactive audio path at the core sample rate—muted on macOS
because the null audio backend fails open—`--log` output, `--diagnostics` log
summary, and the Hub overlay with Hub/recents, Settings, managed saves, Log
and Firmware). Debug views and launching a different ROM from the Hub remain
DS-only; `launch_supported=false` disables the Launch button and makes `LaunchRom`
a logged no-op in console sessions. Console Hub sessions also pause audio while
the Hub is open, route Log text input without triggering emulator hotkeys, and
seed the active ROM in recents so managed saves infer the console.

This package is a `Dust Blood UI.app` bundle built with the official Blood `ui`
macOS host (AppKit + Metal).

## Package contents

- `Contents/MacOS/dust-desktop-ui` — release binary (`dust_desktop_ui.main`)
- `Contents/Info.plist` — bundle metadata and `.nds`/`.3dsx`/`.nro` document types
- `Contents/Resources/README.md` — this file
- `Contents/Resources/LICENSE` — Dust license (GNU GPL v3)
- `Contents/Resources/THIRD-PARTY-NOTICES.md` — Blood UI (MIT) and other notices
- `Contents/Resources/dust-blood-ui.svg` — application icon artwork
- `Contents/Resources/AppIcon.icns` — only when the packager provided an `.icns`

## Runtime requirements

- macOS 15.0 or newer (`LSMinimumSystemVersion`; Blood's macOS deployment floor).
- An Apple silicon or Intel Mac matching the package architecture (`@@ARCH@@`).
- The official Blood `ui` macOS host links only system frameworks supplied by
  macOS: AppKit, Metal, QuartzCore, CoreText, CoreGraphics, ImageIO,
  UniformTypeIdentifiers, Carbon, CoreVideo and IOSurface. No `wgpu-native`
  dylib is needed or bundled on macOS.
- **Platform helpers and untested status:** this package has only been
  statically checked on Linux, not built or run on macOS. The manifests select
  portable null C backends on macOS: `desktop_audio` uses
  `c/desktop_audio_null.c` (open fails, UI muted) and `desktop_gamepad` uses
  `c/gamepad_null.c` (opens with no devices), so compile/check/launch paths
  work without Linux libraries, but there is no sound or gamepad support until
  native CoreAudio/gamepad backends exist. `desktop_presence_ipc` uses the
  POSIX UDS `c/discord_ipc.c`, and `desktop_dialogs` falls back to
  `std.os.target` when `OS`/`OSTYPE` are unset. `--no-audio` and
  `--no-gamepad` remain available at runtime.

## How to run

Extract the zip or mount the dmg, then either launch the app from Finder or run
the executable directly with a ROM:

```bash
"/Volumes/Dust Blood UI @@VERSION@@/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" --rom game.nds
```

Or launch the extracted app with arguments:

```bash
open "Dust Blood UI.app" --args --rom game.nds
```

The command-line interface matches the Linux package:

```text
dust-desktop-ui --rom <path> [options]
  --rom <path>         Nintendo DS/3DS/Switch ROM (required)
  --console <name>     auto|ds|3ds|switch (default: auto)
  --headless           run without opening a UI window (with --bench-frames)
  --headless-frames N  run N frames headless and print DESKTOP_UI_BENCH
  --bench-frames N     run N frames and print DESKTOP_UI_BENCH (windowed unless --headless)
  --soak-seconds S     run interactive presentation loop for S seconds, print DESKTOP_UI_SOAK and exit
  --no-audio           disable interactive audio output
  --no-gamepad         disable interactive gamepad input
  --discord-client-id <id> Discord rich presence client id (or $DUST_DISCORD_CLIENT_ID)
  --no-presence        disable Discord rich presence
  --config <path>      config file (default: $XDG_CONFIG_HOME/dust/blood_desktop.json
                       or ~/.config/dust/blood_desktop.json)
  --log <path>         write interactive session log to file (DS/3DS/Switch)
  --screenshot-dir <dir> directory for F12 screenshots (default: screenshots)
  --diagnostics <path> write redacted diagnostics report JSON
  --help, -h           show help
```

`--flag value` and `--flag=value` forms are accepted for options that take a
value; the ROM path may also be passed positionally. `--console auto` detects
the console from the ROM header magic and file extension. `--headless` requires
either `--headless-frames N` or `--bench-frames N`; `--headless-frames` itself
implies headless mode. `--soak-seconds` runs the interactive loop for the given
seconds and cannot be combined with `--headless`, `--headless-frames` or
`--bench-frames`. `--diagnostics` works with headless, benchmark and
interactive runs, writing a redacted JSON report with ROM metadata, pacing,
environment information and (for interactive runs) a log summary.

### Interactive controls

These controls apply to interactive DS and 3DS/Switch modes; Debug views and
launching a recent ROM from the Hub remain DS-only (in console sessions Debug
is hidden, `launch_supported=false` gates Launch actions with the Launch button
disabled, and `LaunchRom` is a logged no-op). The 3DS/Switch interactive window
uses the software renderer with input, F5/F9 quick save/load, F12 screenshots,
quit support, startup config loading with keyboard overrides, the interactive
audio path at the core sample rate (DS 32768, 3DS 32728, Switch 48000 Hz; DS
DC/gain adjust is DS-only; muted on macOS because the null backend fails
open), `--log` output, `--diagnostics` log summary, and the Hub overlay
(Hub/recents, Settings persisting config and reopening audio at the console
rate, managed saves slots using generic slots with preview/`rom_hash` guard and
console inference from the seeded active ROM recent, Log and Firmware; emulation
and audio pause while the Hub is open, and Log text input does not trigger
emulator hotkeys).

- `F12` — save a PNG screenshot into `--screenshot-dir` (default
  `screenshots`, relative to the process working directory) when the emulation
  view is active
- `Esc` — quit when the Hub is closed; close the Hub or go back when it is open
- `F2` (or `m`) — toggle the Start Hub; emulation and audio pause while the Hub is open
- `F5` / `F9` — quick save / quick load (slot 0, `quicksave.slot`, in the saves
  directory)
- `P` — pause/resume emulation while the Hub is closed
- `Space` (fast-forward) and `V` (vsync) are mapped in the default bindings but
  are currently no-ops in the UI
- DS controls: `X`/`Z`/`S`/`A` = DS `A`/`B`/`X`/`Y`, `Q`/`W` = `L`/`R`,
  arrow keys = D-pad, `Enter` = `Start`, `Tab` = `Select`
- Hub: `Up`/`Down` select a recent ROM, `Enter` launches it in DS sessions
  (logged no-op in 3DS/Switch), `s` opens Saves, `g` opens Settings,
  `d` opens Debug (DS-only; hidden in 3DS/Switch), `f` opens Firmware,
  `l` opens Log, `r` rescans the ROM library, `q` quits
- Settings: `Up`/`Down` select, `Enter` toggles/changes, `Esc`/`Backspace` goes back
- Saves: `Up`/`Down` select, `1`-`9` select a slot, `s` save, `l` load,
  `d` delete, `Enter` saves the selected slot, `Esc`/`Backspace` goes back
- Debug (DS sessions only): `Up`/`Down` select, `PageUp`/`PageDown` page,
  `Enter` activates, `Esc`/`Backspace` goes back
- Firmware: `Enter` or `r` refreshes, `s` rescans, `Esc`/`Backspace` goes back
- Log: `Up`/`Down` move, `PageUp`/`PageDown` page, `Home`/`End` jump,
  `Left`/`Right` change level, `Backspace` deletes search text, typing appends
  to the search filter without triggering emulator hotkeys, `Esc` closes the Log

Keyboard bindings can be overridden with `input.keyboard` in the config file
(applies to interactive input bindings for DS and 3DS/Switch).
Touch input is supported in interactive DS mode; gamepad input requires a
native gamepad backend, and on macOS the null backend reports no devices. Use
`--no-gamepad` to disable gamepad polling.

### Smoke test

```bash
"/path/to/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" --rom game.nds --headless-frames 30
```

This prints a `DESKTOP_UI_BENCH backend=blood_ui_headless ... fb_hash=...` line
and exits. Headless and benchmark runs use deterministic input and also work
for 3DS and Switch ROMs, for example:

```bash
"/path/to/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" \
  --console 3ds --rom homebrew_3ds.3dsx --headless-frames 5
"/path/to/Dust Blood UI.app/Contents/MacOS/dust-desktop-ui" \
  --console switch --rom homebrew_nx.nro --headless-frames 5
```

## Gatekeeper and code signing

The package script does not sign or notarize unless you pass the environment
hooks:

- `CODESIGN_IDENTITY="Developer ID Application: ..."` signs the `.app` with the
  hardened runtime and a secure timestamp (`CODESIGN_ENTITLEMENTS` optionally
  passes entitlements).
- `NOTARIZE_PROFILE="profile-name"` submits the `.dmg` (or `.zip` if no dmg was
  created) with `xcrun notarytool` and staples the dmg.

Unsigned or ad-hoc builds downloaded through a browser carry a quarantine flag;
Gatekeeper may refuse them. For local testing, remove the flag:

```bash
xattr -dr com.apple.quarantine "Dust Blood UI.app"
```

For public distribution, sign with a Developer ID Application certificate and
notarize.

## User data and legal notes

- Settings are read from `$XDG_CONFIG_HOME/dust/blood_desktop.json` or
  `~/.config/dust/blood_desktop.json` unless `--config` is given. Changing
  settings in the Hub writes them back to that file, and `recents.json` is
  stored in the same directory.
- Quick saves and savestates use `paths.saves_dir` from the config (default
  `saves`, relative to the process working directory). F5/F9 use
  `quicksave.slot` in that directory.
- DS battery backup `.sav` files are written next to the ROM, unless
  `paths.saves_dir` is set to a non-default directory, in which case they are
  stored there. The Hub scans `paths.rom_dir` (default `roms`) and
  `paths.firmware_dir` (default `firmware`).
- `--log` appends buffered interactive log entries to the given file when a
  DS, 3DS or Switch interactive session exits. Screenshots default to
  `screenshots` in the working directory.
- The document-type associations in `Info.plist` are metadata only; startup from
  the CLI with `--rom <path>` (and `--console` when auto-detection is not
  enough) is the supported path. Finder document-open events are not wired to
  the CLI by the Blood `ui` host.
- No Nintendo DS, 3DS or Switch ROM, BIOS, firmware or other copyrighted
  console files are included. Supply your own legally obtained ROMs and
  firmware.
- Dust is distributed under the GNU General Public License v3; see `LICENSE`.
  Blood UI packages are MIT-licensed (Copyright (c) 2026 Anomaly); see
  `THIRD-PARTY-NOTICES.md`.
