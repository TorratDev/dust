# Dust Blood UI @@VERSION@@ — Linux x86_64

`dust-desktop-ui` is the Blood UI desktop frontend for Dust, with Nintendo DS,
3DS and Switch ROM support. Nintendo DS interactive mode provides the Hub,
settings, saves, debug/firmware/log views, audio and battery saves; 3DS and
Switch support headless/benchmark runs plus an interactive window (input,
F5/F9 quick save/load, F12 screenshots, quit, startup config loading with
keyboard overrides, interactive audio at the core sample rate, `--log` output
and `--diagnostics` log summary, and the Hub overlay covering Hub/recents,
Settings, managed saves slots, Log and Firmware; console Hub sessions pause
audio while the Hub is open, route Log text input without triggering emulator
hotkeys, seed the active ROM in recents so managed saves infer the console,
and gate Launch with `launch_supported=false`). Debug views and launching a
different ROM from the Hub remain DS-only; the Launch button is disabled and
`LaunchRom` is a logged no-op in 3DS/Switch sessions.

This package contains the release binary, desktop entry, icon and documentation.

## Package contents

- `bin/dust-desktop-ui` — release binary (`dust_desktop_ui.main`)
- `share/applications/dust-blood-ui.desktop` — desktop entry (DS/3DS ROM MIME types)
- `share/icons/hicolor/scalable/apps/dust-blood-ui.svg` — application icon
- `share/doc/dust-blood-ui/README.md` — this file
- `share/doc/dust-blood-ui/LICENSE` — Dust license (GNU GPL v3)
- `share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md` — Blood UI (MIT) and other notices
- `install.sh` — optional per-prefix installer

## Runtime requirements

- Linux x86_64 with a Vulkan driver (for example Mesa/lavapipe or a vendor driver).
- A Wayland or X11 session with `xkbcommon` and `xcb`/Wayland client libraries.
- `FreeType`, `HarfBuzz` and `Fontconfig` for text rendering.
- ALSA (`libasound.so.2`) for interactive audio (optional with `--no-audio`).
- **`wgpu-native` v29 shared library (`libwgpu_native.so`)**. It is dynamically
  linked by the official Blood UI Linux host and is **not bundled** in this
  tarball. Install it from the wgpu-native v29 release (for example into
  `/usr/local/lib` and run `ldconfig`), or point `LD_LIBRARY_PATH` at the
  directory containing `libwgpu_native.so`.

The binary is dynamically linked against `libwgpu_native.so` and may retain the
build machine's `RUNPATH` (for example a `/tmp/...` path). On glibc systems the
dynamic loader searches `LD_LIBRARY_PATH` before the binary's `RUNPATH`, the
loader cache and the default system paths, so a local library still works even
if the recorded `RUNPATH` does not exist; system-wide installs should run
`ldconfig` after installing it. If startup fails with
`libwgpu_native.so: cannot open shared object file`, set `LD_LIBRARY_PATH`:

```bash
export LD_LIBRARY_PATH="/path/to/wgpu-native/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
```

## How to run

Extract the tarball and run directly:

```bash
tar -xzf dust-blood-ui-@@VERSION@@-linux-x86_64.tar.gz
cd dust-blood-ui-@@VERSION@@-linux-x86_64
./bin/dust-desktop-ui --rom game.nds
```

Or install into a prefix (default `/usr/local`; use a user prefix to avoid root):

```bash
./install.sh                       # /usr/local
./install.sh --prefix "$HOME/.local"
dust-desktop-ui --rom game.nds
```

Installing into `/usr/local` also makes `dust-desktop-ui` available on `PATH`
and registers the desktop entry/icon for file managers (run
`update-desktop-database` / `gtk-update-icon-cache` if your desktop does not
pick them up automatically).

### Command line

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
implies headless mode. `--diagnostics` works with headless, benchmark and
interactive runs, writing a redacted JSON report with ROM metadata, pacing,
environment information and (for interactive runs) a log summary.

### Interactive controls

These controls apply to interactive DS and 3DS/Switch modes; Debug views and
launching a recent ROM from the Hub remain DS-only (in console sessions Debug
is hidden, `launch_supported=false` gates Launch actions with the Launch button
disabled, and `LaunchRom` is a logged no-op). The 3DS/Switch interactive window
uses the software renderer with input, F5/F9 quick save/load, F12 screenshots,
quit support, interactive audio at the core sample rate (DS 32768, 3DS 32728,
Switch 48000 Hz; DS DC/gain adjust is DS-only), keyboard overrides from the
loaded config, startup config loading, `--log` output and `--diagnostics` log
summary, plus the Hub overlay (Hub/recents, Settings persisting config and
reopening audio at the console rate, managed saves slots using generic slots
with preview/`rom_hash` guard and console inference from the seeded active ROM
recent, Log and Firmware; emulation and audio pause while the Hub is open, and
Log text input does not trigger emulator hotkeys).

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
Gamepad and touch input are also supported in interactive DS mode; use
`--no-gamepad` to disable gamepad polling.

### Smoke test

```bash
./bin/dust-desktop-ui --rom game.nds --headless-frames 30
```

This prints a `DESKTOP_UI_BENCH backend=blood_ui_headless ... fb_hash=...` line
and exits. Headless and benchmark runs use deterministic input and also work
for 3DS and Switch ROMs, for example:

```bash
./bin/dust-desktop-ui --console 3ds --rom homebrew_3ds.3dsx --headless-frames 5
./bin/dust-desktop-ui --console switch --rom homebrew_nx.nro --headless-frames 5
```

For the repository's homebrew 3D DS test ROM (not included in this package) at
30 frames the known hash is `0xbc52c854787b4034`; see
`experiments/blood-dust/README.md` for all known hashes.

### Packaging and verification

From a repository checkout (`experiments/blood-dust`):

```bash
# Build and package into target/dist; add --no-build (alias --skip-build) to
# reuse target/dust-desktop-ui and bypass the Blood build.
tools/package_desktop_ui.sh --version 0.1.0 --out-dir target/dist

# Reproducible tarball check: builds twice with umask 002/022 and the same
# SOURCE_DATE_EPOCH (default 1700000000), compares sha256/bytes, verifies
# contents/modes (755 dirs/executables, 644 files) and runs the static
# packaging check. Options: --version, --epoch, --out-dir, --keep.
tools/verify_packaging_repro.sh

# Headless UI verification: default 7/7 (5 DS ROMs at 30 frames plus
# 3DS/Switch at 5 frames); --skip-consoles runs only the 5 DS ROMs.
tools/verify_desktop_ui.sh
tools/verify_desktop_ui.sh --skip-consoles

# Interactive smoke under Xvfb with xdotool and python3: window mapping,
# F5/F9 quick save/load, F12 PNG screenshot, F2 Hub, Escape quit, log and
# diagnostics JSON (--console ds|3ds|switch or SMOKE_DESKTOP_UI_CONSOLE,
# default ds; DS/3DS/Switch verified). Missing prerequisites print SKIP and
# exit 0; --strict exits 2 instead. This script never builds; --skip-build is
# accepted for parity with the other tools.
tools/smoke_desktop_ui_interactive.sh --skip-build
tools/smoke_desktop_ui_interactive.sh --console 3ds --skip-build
tools/smoke_desktop_ui_interactive.sh --console switch --skip-build
```

`verify_packaging_repro.sh` reuses `target/dust-desktop-ui` (it passes
`--no-build` internally), and `verify_desktop_ui.sh` builds by default unless
given `--skip-build` (missing homebrew ROMs are generated into `target/roms`).

## User data and legal notes

- Settings are read from `$XDG_CONFIG_HOME/dust/blood_desktop.json` (or
  `~/.config/dust/blood_desktop.json`) unless `--config` is given. Changing
  settings in the Hub writes them back to that file, and `recents.json` is
  stored in the same directory.
- Quick saves and savestates use `paths.saves_dir` from the config (default
  `saves`, relative to the process working directory).
- DS battery backup `.sav` files are written next to the ROM, unless
  `paths.saves_dir` is set to a non-default directory, in which case they are
  stored there. The Hub scans `paths.rom_dir` (default `roms`) and
  `paths.firmware_dir` (default `firmware`).
- `--log` appends buffered interactive log entries to the given file when the
  session exits. Screenshots default to `screenshots` in the working directory.
- No Nintendo DS, 3DS or Switch ROM, BIOS, firmware or other copyrighted console
  files are included. Supply your own legally obtained ROMs and firmware.
- Dust is distributed under the GNU General Public License v3; see `LICENSE`.
  Blood UI packages are MIT-licensed (Copyright (c) 2026 Anomaly); see
  `THIRD-PARTY-NOTICES.md`. System libraries and `libwgpu_native.so` are not
  bundled and remain under their own licenses.
