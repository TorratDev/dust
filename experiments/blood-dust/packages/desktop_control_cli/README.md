# desktop_control_cli

One-shot command-line client for a running `dust_desktop_control` daemon. It
builds JSON-RPC requests with `desktop_control_client` and sends them over a
Unix domain socket or loopback HTTP transport from `desktop_control_client_ipc`.

## Run

```
dust_desktop_control_cli --socket /tmp/dust.sock status
DUST_CONTROL_SOCKET=/tmp/dust.sock dust_desktop_control_cli status
dust_desktop_control_cli --http 8080 status
```

`--socket` and `--http` (`127.0.0.1`) are mutually exclusive; with neither,
`DUST_CONTROL_SOCKET` is used. Results print as JSON (pretty-printed by
default, compact with `--json`); JSON-RPC errors print to stdout and exit
nonzero. Usage and transport errors print to stderr.

Commands: `status`, `load-rom`, `run-frames`, `reset`, `set-input`,
`memory-read`, `memory-write`, `register-read`, `register-write`, `disasm`,
`save-state`, `load-state`, `screenshot`, `fb-hash`, `audio-hash`,
`audio-samples`, `quit`. Addresses and values accept decimal or `0x` hex.

## Test

From `experiments/blood-dust`:

```
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood check packages/desktop_control_cli
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood test packages/desktop_control_cli
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood lint packages/desktop_control_cli
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood build dust_desktop_control_cli.main --release -o target/dust_desktop_control_cli
python3 packages/desktop_control_cli/tests/smoke.py \
  target/dust_desktop_control_cli target/dust_desktop_control \
  target/roms/homebrew_ds.nds
```

`tests/smoke.py` covers global CLI checks, socket transport via `--socket` and
`DUST_CONTROL_SOCKET`, and HTTP transport against the real
`dust_desktop_control` daemon. The same build and smoke test run as part of
`tools/ci_checks.sh` when the daemon, `target/roms/homebrew_ds.nds` and
`python3` are available; the explicit command above runs them standalone.
