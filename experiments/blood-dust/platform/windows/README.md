# Windows packaging templates (not tested on Windows here)

Templates and packaging script for a native Windows x86_64 package of the Blood
desktop UI. The official Blood `ui` package supports Windows with an experimental
Win32/Direct3D 12/DirectWrite host; this repository's automated packaging
verification still runs on Linux only, so `package.ps1` and `installer.nsi` have
not been executed on Windows. `PACKAGE-README.md` documents the current
desktop_ui CLI and interactive features (DS/3DS/Switch, Hub, saves, screenshots,
diagnostics).

## Files

- `package.ps1` — builds `dust_desktop_ui.main`, stages
  `dust-blood-ui-<version>-windows-x86_64/{dust-desktop-ui.exe,README.md,LICENSE,THIRD-PARTY-NOTICES.md}`,
  and creates a `.zip` with `Compress-Archive`.
- `PACKAGE-README.md` — end-user README template rendered into the staged
  `README.md` (`@@VERSION@@` placeholder).
- `THIRD-PARTY-NOTICES.md` — notices copied into the staged package.
- `installer.nsi` — optional NSIS 3 installer template (app name, exe, Start
  Menu/desktop shortcuts, install dir, uninstaller, optional `/DICON`).

## Host prerequisites

From Blood's Windows guide (`docs/windows-bootstrap.md`) and the official
`pkg/ui` README:

- **64-bit Windows 10 or 11 on x86-64**. Windows support in Blood 0.0.26 is
  experimental; `pkg/ui`'s Windows host is marked experimental in the package
  README (desktop app tests passed on an earlier compiler, not rerun since its
  store was rewritten).
- **LLVM:** `clang.exe` (Clang 16 or newer) and `lld-link.exe` on `PATH` or in
  the usual LLVM/Visual Studio/Scoop directories. Blood uses `$env:BLOOD_CC`
  if you need a specific `clang.exe`.
- **Visual Studio Build Tools** with the C++ desktop workload and a Windows 10
  or 11 SDK (for the system headers/libraries the `ui` C sources need).
- **PowerShell 7 (`pwsh`)** recommended (the guide requires PowerShell 7 for
  packaging; `package.ps1` also aims to stay Windows PowerShell 5.1
  compatible, but 5.1 was not tested here).
- Blood **0.0.26** for Windows x86_64 from a release archive or a local build.
  Set `BLOOD_BIN=C:\path\to\blood.exe` or put `blood.exe` on `PATH`. The script
  defaults `BLOOD_TOOLCHAIN` to `local`.

The official `ui` Windows manifest links these Windows system libraries only
(`pkg/ui/package.blood`):

```text
d3d12 dxgi dwrite dcomp dwmapi imm32 ole32 oleaut32 dxguid user32 gdi32
```

They are built into Windows; there is no `wgpu_native.dll` or other external
DLL to bundle (unlike the Linux host).

**Platform helpers:** `desktop_audio` and `desktop_gamepad` now select portable
null C backends on Windows (`c/desktop_audio_null.c`, `c/gamepad_null.c`)
instead of the Linux ALSA/evdev helpers, so they can compile/check without
Linux libraries. Audio open returns an error and the UI stays muted; gamepad
open succeeds with no devices. `desktop_presence_ipc` uses the null shim
`c/discord_ipc_null.c` on Windows (Linux/macOS use the POSIX UDS
`c/discord_ipc.c`), and `desktop_dialogs` falls back to `std.os.target` when
`OS`/`OSTYPE` are unset. No sound or gamepad support is available on Windows
until native WASAPI/gamepad backends are added; real Windows compile/runtime is
still unverified here. `--no-audio` and `--no-gamepad` remain available at
runtime.

## Build and package

From `experiments/blood-dust/` on a Windows host:

```powershell
pwsh -File platform\windows\package.ps1 --Version 0.1.0
# reuse an existing target\dust-desktop-ui.exe:
pwsh -File platform\windows\package.ps1 --SkipBuild --Version 0.1.0 --OutDir target\dist
```

`-Version`, `-SkipBuild`, `-OutDir`, `-Help` and `--no-build` are also accepted.
The build command is:

```powershell
blood.exe build dust_desktop_ui.main --release --opt 3 --lto full -o target\dust-desktop-ui.exe
```

Outputs under `target\dist\` by default:

- `dust-blood-ui-<version>-windows-x86_64\dust-desktop-ui.exe`
- `dust-blood-ui-<version>-windows-x86_64\README.md`
- `dust-blood-ui-<version>-windows-x86_64\LICENSE`
- `dust-blood-ui-<version>-windows-x86_64\THIRD-PARTY-NOTICES.md`
- `dust-blood-ui-<version>-windows-x86_64.zip` (when `Compress-Archive` exists)

Run the staged binary:

```powershell
.\target\dist\dust-blood-ui-0.1.0-windows-x86_64\dust-desktop-ui.exe --rom game.nds
```

Smoke test (headless, no window):

```powershell
.\target\dist\dust-blood-ui-0.1.0-windows-x86_64\dust-desktop-ui.exe --rom game.nds --headless-frames 30
```

## Optional NSIS installer

With NSIS 3 installed (`makensis` on `PATH`), from `experiments/blood-dust/`
after building the portable package:

```powershell
makensis /DVERSION=0.1.0 platform\windows\installer.nsi
```

This reads `dist\dust-blood-ui-0.1.0-windows-x86_64\` and writes
`dust-blood-ui-0.1.0-windows-x86_64-setup.exe` in the current directory.
Override `/DSOURCE_DIR=...` and `/DOUTPUT_DIR=...` if your package lives
elsewhere. It installs to `$PROGRAMFILES64\Dust Blood UI`, creates Start Menu
and desktop shortcuts, and registers an uninstaller. Optional defines:
`/DICON=path\to\icon.ico` (installer/uninstaller icon), `/DAPP_NAME=...`,
`/DAPP_EXE=...`, `/DINSTALL_DIR=...`.

The installer does not register a `.nds` file association by default; a
commented snippet in `installer.nsi` shows an `OpenWithProgids` association
using `--rom "%1"` if you want one.

## Limitations

- **Not built or tested on Windows in this environment** (Linux host; no
  Windows runner or PowerShell). Only static checks were performed on Linux.
- **Audio/gamepad are null stubs on Windows:** `desktop_audio`
  (`c/desktop_audio_null.c`) fails to open and leaves the UI muted,
  `desktop_gamepad` (`c/gamepad_null.c`) opens with no devices, and
  `desktop_presence_ipc` uses `c/discord_ipc_null.c` (no Discord presence).
  This allows a Windows build/typecheck path but provides no sound, gamepad or
  Discord presence until native WASAPI/gamepad/IPC backends exist. Real Windows
  compilation and runtime behavior have not been verified in this environment.
- The package is x86_64 only; no ARM64 build or installer template is provided.
- Blood does not embed a Windows icon or `VERSIONINFO` resource into the exe
  from this packaging script; `installer.nsi` accepts an optional `.ico` for the
  installer UI. Exe icon/version metadata is a follow-up.
- `Compress-Archive` zip layout keeps the staged directory at the archive root;
  not verified on Windows here.
- File associations remain optional metadata; the app reads `--rom <path>` and
  `--console auto|ds|3ds|switch`. DS, 3DS and Switch are supported by the CLI:
  DS has interactive Hub/saves/debug/firmware/log/audio/battery-sidecar
  support, while 3DS and Switch use the software renderer for
  headless/benchmark and interactive runs with input, F5/F9 quick save/load,
  screenshots, `--log`, `--diagnostics`, quit, startup config loading with
  keyboard overrides, the same interactive audio path at the core sample rate
  (DS 32768, 3DS 32728, Switch 48000 Hz; DS DC/gain adjust is DS-only; muted
  on Windows because the null audio backend fails open), and the Hub overlay
  (Hub/recents, Settings, managed saves, Log, Firmware; emulation and audio
  pause while the Hub is open, Log text input does not trigger emulator hotkeys,
  and managed saves infer the console from the seeded active ROM recent). Debug
  views and LaunchRom/ROM switching remain DS-only (`launch_supported=false`
  disables the Launch button and makes `LaunchRom` a logged no-op in console
  sessions).
- F12 screenshots (`--screenshot-dir`), `--diagnostics <path>`, `--log <path>`,
  `--config <path>`, `--no-audio` and `--no-gamepad` are implemented by the
  current CLI; their Windows runtime behavior is included in the untested
  status above.
