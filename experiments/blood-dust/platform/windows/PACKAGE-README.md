# Dust Blood UI @@VERSION@@ — Windows x86_64

`dust-desktop-ui.exe` is the Blood UI desktop frontend for Dust, with Nintendo
DS, 3DS and Switch ROM support. Nintendo DS interactive mode provides the Hub,
settings, saves, debug/firmware/log views and battery saves (audio playback
requires a native audio backend, which Windows does not have yet); 3DS and
Switch support headless/benchmark runs plus an interactive window (input,
F5/F9 quick save/load, screenshots, quit, startup config loading with keyboard
overrides, interactive audio path at the core sample rate—muted on Windows
because the null audio backend fails open—`--log` output, `--diagnostics` log
summary, and the Hub overlay with Hub/recents, Settings, managed saves, Log
and Firmware). Debug views and launching a different ROM from the Hub remain
DS-only; `launch_supported=false` disables the Launch button and makes `LaunchRom`
a logged no-op in console sessions. Console Hub sessions also pause audio while
the Hub is open, route Log text input without triggering emulator hotkeys, and
seed the active ROM in recents so managed saves infer the console.

This package is a portable folder built with the official Blood `ui` Windows
host (Win32 + Direct3D 12 + DirectWrite).

## Package contents

- `dust-desktop-ui.exe` — release binary (`dust_desktop_ui.main`)
- `README.md` — this file
- `LICENSE` — Dust license (GNU GPL v3)
- `THIRD-PARTY-NOTICES.md` — Blood UI (MIT) and other notices

## Runtime requirements

- 64-bit Windows 10 or 11 on x86-64 (Blood's experimental Windows host).
- The official Blood `ui` Windows host links only Windows system libraries:
  `d3d12`, `dxgi`, `dwrite`, `dcomp`, `dwmapi`, `imm32`, `ole32`, `oleaut32`,
  `dxguid`, `user32` and `gdi32`. They ship with Windows; no `wgpu_native.dll`
  or other runtime DLL needs to be staged or bundled.
- A Direct3D 12 capable GPU/driver for the windowed UI. Headless frame runs
  (`--headless-frames`) do not open a window.
- **Platform helpers and untested status:** this package has only been
  statically checked on Linux, not built or run on Windows. The manifests
  select portable null C backends on Windows: `desktop_audio` uses
  `c/desktop_audio_null.c` (open fails, UI muted), `desktop_gamepad` uses
  `c/gamepad_null.c` (opens with no devices), and `desktop_presence_ipc` uses
  `c/discord_ipc_null.c` (no Discord presence), so compile/check/launch paths
  work without Linux libraries, but there is no sound, gamepad or Discord
  presence support until native WASAPI/gamepad/IPC backends exist.
  `desktop_dialogs` falls back to `std.os.target` when `OS`/`OSTYPE` are
  unset. `--no-audio` and `--no-gamepad` remain available at runtime.

## How to run

Extract the zip, open a terminal in the extracted folder, and run:

```powershell
.\dust-desktop-ui.exe --rom game.nds
```

The command-line interface is:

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
                       or $HOME/.config/dust/blood_desktop.json)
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

On cmd.exe/PowerShell `HOME` may be unset; set `HOME`, set `XDG_CONFIG_HOME`,
or pass `--config <path>` to choose the config location explicitly.

### Interactive controls

These controls apply to interactive DS and 3DS/Switch modes; Debug views and
launching a recent ROM from the Hub remain DS-only (in console sessions Debug
is hidden, `launch_supported=false` gates Launch actions with the Launch button
disabled, and `LaunchRom` is a logged no-op). The 3DS/Switch interactive window
uses the software renderer with input, F5/F9 quick save/load, F12 screenshots,
quit support, startup config loading with keyboard overrides, the interactive
audio path at the core sample rate (DS 32768, 3DS 32728, Switch 48000 Hz; DS
DC/gain adjust is DS-only; muted on Windows because the null backend fails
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
native gamepad backend, and on Windows the null backend reports no devices. Use
`--no-gamepad` to disable gamepad polling.

### Smoke test

```powershell
.\dust-desktop-ui.exe --rom game.nds --headless-frames 30
```

This prints a `DESKTOP_UI_BENCH backend=blood_ui_headless ... fb_hash=...` line
and exits. Headless and benchmark runs use deterministic input and also work
for 3DS and Switch ROMs, for example:

```powershell
.\dust-desktop-ui.exe --console 3ds --rom homebrew_3ds.3dsx --headless-frames 5
.\dust-desktop-ui.exe --console switch --rom homebrew_nx.nro --headless-frames 5
```

## User data and legal notes

- Settings are read from `$XDG_CONFIG_HOME/dust/blood_desktop.json` or
  `$HOME/.config/dust/blood_desktop.json` unless `--config` is given. Changing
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
- No Nintendo DS, 3DS or Switch ROM, BIOS, firmware or other copyrighted
  console files are included. Supply your own legally obtained ROMs and
  firmware.
- Dust is distributed under the GNU General Public License v3; see `LICENSE`.
  Blood UI packages are MIT-licensed (Copyright (c) 2026 Anomaly); see
  `THIRD-PARTY-NOTICES.md`.
- Windows support in Blood 0.0.26 is experimental; the official `ui` Windows
  host passed its tests on an earlier compiler according to Blood's Windows
  guide.
