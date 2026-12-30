# desktop_dialogs

Pure Blood model, command builders, output parsers and backend selection for native
file/folder dialogs in the Dust desktop frontend, plus an opt-in host execution layer
(`caps: [.Process, .Env, .Fs]`; pure builders/parsers use no capabilities).

## Model

- `FileDialogKind`: `OpenRom`, `OpenFirmwareDir`, `SaveState`, `OpenState`,
  `SelectDirectory`, `OpenConfig`, `SaveConfig`.
- `FileDialogRequest`: kind, title, initial directory, default name, extension
  filters and `multiple` flag. Constructors:
  - `FileDialogRequest.open_rom(dir)`
  - `FileDialogRequest.open_firmware_dir(dir)`
  - `FileDialogRequest.save_state(dir, name)`
  - `FileDialogRequest.open_state(dir)`
  - `FileDialogRequest.select_directory(dir)`
  - `FileDialogRequest.open_config(dir)`
  - `FileDialogRequest.save_config(dir, name)`
- `DialogResult`: `Cancelled`, `Selected(path)`, `SelectedMany(paths)` or
  `Error { code, message }`.
- `validate_request(req)` rejects empty titles, control characters in paths,
  path separators in default names, filters on directory dialogs, invalid
  extensions and multiple selection for save/folder kinds.

## Backends and commands

`DialogBackend`: `LinuxXdg` (zenity alias for a generic XDG Linux desktop),
`Zenity`, `Kdialog`, `MacOS`, `PowerShell`, `None`.

Builders return argv arrays; the host is responsible for running them (no shell):

- `zenity_argv(req)` -> `zenity --file-selection [--save|--directory] [--multiple
  --separator=\n] --title=... --filename=... --file-filter=...`
- `kdialog_argv(req)` -> `kdialog --title ... [--multiple]
  --getopenfilename|--getsavefilename start filter` or
  `--getexistingdirectory start`
- `macos_argv(req)` / `macos_script(req)` -> `osascript -e <AppleScript>`
  (`choose file`, `choose folder`, `choose file name with prompt`, multiple
  selections loop)
- `powershell_argv(req)` / `powershell_script(req)` -> `powershell.exe
  -NoProfile -STA -Command <script>` using
  `System.Windows.Forms.OpenFileDialog`, `SaveFileDialog`, `FolderBrowserDialog`
- `command_argv(req, backend)` / `command_line(req, backend)` dispatch and
  shell-quote for display. `None` returns an error.
- `shell_quote`, `applescript_quote`, `powershell_quote` escape names/titles for
  each target; `argv_to_command_line` joins an argv with shell quoting.

`parse_result(backend, exit_code, stdout, stderr)` parses newline/CRLF-separated
output into `Selected`/`SelectedMany`, treats cancel exit codes per backend as
`Cancelled` (`zenity`/`kdialog` exit 1; `osascript` exit 1 with cancel stderr or
empty stderr; PowerShell script exits 1 with empty stderr), and returns `Error`
with `no_backend`, `empty_selection` or `exit_<code>` codes.

Save helpers: `ensure_extension(path, ext)` forces an extension case-insensitively,
`ensure_save_name(req, path)` forces `.slot`/`.json` for save kinds, and
`apply_save_extension(req, result)` rewrites successful selections.

## Backend selection

`select_backend(env, flags)` is pure and only reads the provided map:

1. `flags.force` wins.
2. `DUST_DIALOG_BACKEND` (`zenity`, `kdialog`, `xdg`/`linux`, `macos`,
   `powershell`/`windows`, `none`/`off`; unknown -> `None`; `auto` falls through).
3. Windows (`OS=Windows_NT`, `WINDIR`, `SYSTEMROOT`) -> `PowerShell`.
4. macOS (`OS`/`OSTYPE` darwin) -> `MacOS`.
5. Linux with `WAYLAND_DISPLAY` or `DISPLAY`: KDE/Plasma desktop prefers kdialog
   when available, otherwise zenity; other desktops prefer zenity, then kdialog.
   Headless/SSH without a display or without either tool available -> `None`.

`flags.has_zenity` / `has_kdialog` are host-probed availability bits. Explicit
environment/force overrides bypass them. The pure selection function does not probe
PATH itself; `probe_flags()` and `host_env()` / `host_options()` in `runner.blood`
do the host probing and relevant env collection. When neither `OS` nor `OSTYPE`
is present, `host_env()` falls back to `std.os.target()` (`.MacOs` inserts
`OS=macos`, `.Windows` inserts `OS=Windows_NT`, Linux/WASM insert nothing);
existing `OS`/`OSTYPE` values are left untouched.

## Host execution (`runner.blood`)

- `DialogOptions { flags, env, timeout_ns }`: selection inputs and a bounded run
  budget (default 5 minutes; `timeout_ns = 0` disables the budget).
- `ProcessRunner.run(argv, timeout_ns)` executes the builder argv directly via
  `std.sys.Process.run_status` (no shell string), capturing stdout/stderr and the
  exit code; a timed-out child is reported as `RunnerOutput.TimedOut`, spawn
  failures as `RunnerOutput.SpawnFailed`. An optional `program` override can point
  at an absolute executable path; otherwise `argv[0]` is resolved on PATH.
- `run_request(req, options)` selects the backend, builds argv, runs
  `ProcessRunner` and parses the outcome with `parse_result`, then applies
  `apply_save_extension` to successful selections. Invalid requests return
  `Error { code: "invalid_request" }`, missing backends `no_backend`, timeouts
  `timeout`, spawn failures `spawn_failed`, and rejected save paths
  `invalid_selection`.
- `run_request_with(req, options, runner)` is the pure entry point for any
  `DialogRunner` implementation; `FakeRunner` injects scripted `RunnerOutput`
  values in tests without spawning a process.
- Platform execution stays argv-based on every backend: Linux runs the zenity /
  kdialog argv directly, macOS runs `osascript -e <script>`, and Windows runs
  `powershell.exe -NoProfile -STA -Command <script>` without an intermediate shell.

Limits: Linux real-process paths (capture, exit codes, cancel/error mapping,
timeout, temp wrapper script) are covered by native tests; macOS `osascript` and
Windows PowerShell execution are builder-tested only and untested on Linux. The
host execution layer does not itself probe or retry another backend when the
selected tool disappears between `probe_flags()` and spawn.
