#!/usr/bin/env bash
# F0a interactive smoke for dust_desktop_ui under an isolated Xvfb display.
set -euo pipefail

ORIG_ARGS=("$@")
CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

STRICT=0
CONSOLE="${SMOKE_DESKTOP_UI_CONSOLE:-ds}"
ROM_PATH=""
STARTUP_TIMEOUT="${SMOKE_DESKTOP_UI_STARTUP_TIMEOUT:-60}"
EXIT_TIMEOUT="${SMOKE_DESKTOP_UI_EXIT_TIMEOUT:-15}"
KEY_DELAY="${SMOKE_DESKTOP_UI_KEY_DELAY:-0.6}"

usage() {
  cat <<'EOF'
usage: tools/smoke_desktop_ui_interactive.sh [options]

Runs dust_desktop_ui interactively under Xvfb and exercises:
  window mapping, F5 quick save, F9 quick load, F12 screenshot,
  F2 hub open/close, Escape quit, quicksave file, log, diagnostics JSON.

  --strict       Fail (exit 2) instead of skipping when prerequisites are missing.
  --skip-build   Use the existing binary (this script never builds).
  --rom <path>   ROM to launch (default: target/roms/homebrew_<console>).
  --console <name> ds|3ds|switch (default: ds; env SMOKE_DESKTOP_UI_CONSOLE).
  -h, --help     Show this help.

Prerequisites: xdotool, Xvfb (or xvfb-run), python3. Missing prerequisites
print SKIP and exit 0, or exit 2 with --strict.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --strict)
      STRICT=1
      shift
      ;;
    --skip-build)
      # Accepted for parity with the other tools; this script never builds.
      shift
      ;;
    --rom)
      [[ $# -ge 2 ]] || { echo "error: missing value for --rom" >&2; exit 1; }
      ROM_PATH="$2"
      shift 2
      ;;
    --rom=*)
      ROM_PATH="${1#--rom=}"
      shift
      ;;
    --console)
      [[ $# -ge 2 ]] || { echo "error: missing value for --console" >&2; exit 1; }
      CONSOLE="$2"
      shift 2
      ;;
    --console=*)
      CONSOLE="${1#--console=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

missing=()
command -v xdotool >/dev/null 2>&1 || missing+=("xdotool")
if ! command -v Xvfb >/dev/null 2>&1 && ! command -v xvfb-run >/dev/null 2>&1; then
  missing+=("Xvfb (or xvfb-run)")
fi
command -v python3 >/dev/null 2>&1 || missing+=("python3")
if [[ ${#missing[@]} -gt 0 ]]; then
  missing_list="$(printf '%s, ' "${missing[@]}")"
  printf 'SKIP: missing prerequisite(s): %s\n' "${missing_list%, }"
  if [[ "$STRICT" -eq 1 ]]; then
    echo "RESULT: SKIP (--strict)"
    exit 2
  fi
  echo "RESULT: SKIP"
  exit 0
fi

case "$CONSOLE" in
  ds)
    WINDOW_TITLE="Dust DS"
    DEFAULT_ROM="target/roms/homebrew_ds.nds"
    EXPECTED_CONSOLE="DS"
    ;;
  3ds)
    WINDOW_TITLE="Dust 3DS"
    DEFAULT_ROM="target/roms/homebrew_3ds.3dsx"
    EXPECTED_CONSOLE="3DS"
    ;;
  switch)
    WINDOW_TITLE="Dust Switch"
    DEFAULT_ROM="target/roms/homebrew_nx.nro"
    EXPECTED_CONSOLE="Switch"
    ;;
  *)
    echo "error: invalid --console value: $CONSOLE (expected ds|3ds|switch)" >&2
    exit 1
    ;;
esac

if [[ -z "$ROM_PATH" ]]; then
  ROM_PATH="$DEFAULT_ROM"
fi
if [[ "$ROM_PATH" != /* ]]; then
  if [[ -f "$CALLER_PWD/$ROM_PATH" ]]; then
    ROM_PATH="$CALLER_PWD/$ROM_PATH"
  elif [[ -f "$ROOT/$ROM_PATH" ]]; then
    ROM_PATH="$ROOT/$ROM_PATH"
  fi
fi
if [[ ! -f "$ROM_PATH" ]]; then
  echo "error: ROM not found: $ROM_PATH" >&2
  exit 1
fi

BIN="${DUST_DESKTOP_UI_BIN:-$ROOT/target/dust-desktop-ui}"
if [[ ! -x "$BIN" ]]; then
  echo "error: desktop UI binary not found or not executable: $BIN" >&2
  echo "hint: build dust_desktop_ui first or set DUST_DESKTOP_UI_BIN" >&2
  exit 1
fi

# If only xvfb-run is installed, re-exec once inside its server.
if ! command -v Xvfb >/dev/null 2>&1 && [[ -z "${DUST_SMOKE_INSIDE_XVFB_RUN:-}" ]]; then
  export DUST_SMOKE_INSIDE_XVFB_RUN=1
  exec xvfb-run -a -s "-screen 0 1280x1024x24 -nolisten tcp" "$0" "${ORIG_ARGS[@]}"
fi

for libdir in /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu /tmp/opencode/wgpu-native/lib; do
  if [[ -d "$libdir" ]]; then
    case ":${LD_LIBRARY_PATH:-}:" in
      *":$libdir:"*) ;;
      *) export LD_LIBRARY_PATH="$libdir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" ;;
    esac
  fi
done
export DESKTOP_AUDIO_PCM=null

TMP="$(mktemp -d "${TMPDIR:-/tmp}/dust-ui-interactive-smoke.XXXXXX")"
SAVES_DIR="$TMP/saves"
SHOTS_DIR="$TMP/screenshots"
CONFIG="$TMP/config.json"
LOG="$TMP/ui.log"
DIAG="$TMP/diagnostics.json"
STDOUT="$TMP/stdout.txt"
STDERR="$TMP/stderr.txt"
APP_PID=""
XVFB_PID=""
WINDOW=""

pid_alive() {
  local pid="$1" stat=""
  [[ -n "$pid" ]] || return 1
  kill -0 "$pid" 2>/dev/null || return 1
  stat="$(cat "/proc/$pid/stat" 2>/dev/null || true)"
  [[ -n "$stat" && ! "$stat" =~ ^[0-9]+[[:space:]]+\(.*\)[[:space:]]+Z[[:space:]] ]]
}

fail() {
  echo "FAIL: $*" >&2
  if [[ -s "$STDERR" ]]; then
    echo "--- stderr ---" >&2
    tail -n 30 "$STDERR" >&2
  fi
  if [[ -s "$LOG" ]]; then
    echo "--- log ---" >&2
    tail -n 30 "$LOG" >&2
  fi
  echo "RESULT: FAIL" >&2
  exit 1
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  if pid_alive "$APP_PID"; then
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  if pid_alive "$XVFB_PID"; then
    kill "$XVFB_PID" 2>/dev/null || true
    wait "$XVFB_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

start_xvfb() {
  local n i
  for ((n = 90; n < 200; n++)); do
    [[ -e "/tmp/.X11-unix/X$n" || -e "/tmp/.X${n}-lock" ]] && continue
    Xvfb ":$n" -screen 0 1280x1024x24 -nolisten tcp >"$TMP/xvfb.log" 2>&1 &
    XVFB_PID=$!
    for ((i = 0; i < 200; i++)); do
      if ! pid_alive "$XVFB_PID"; then
        break
      fi
      if [[ -S "/tmp/.X11-unix/X$n" ]]; then
        export DISPLAY=":$n"
        return 0
      fi
      sleep 0.05
    done
    if pid_alive "$XVFB_PID"; then
      kill "$XVFB_PID" 2>/dev/null || true
    fi
    wait "$XVFB_PID" 2>/dev/null || true
    XVFB_PID=""
  done
  return 1
}

if [[ -z "${DUST_SMOKE_INSIDE_XVFB_RUN:-}" ]]; then
  start_xvfb || fail "failed to start Xvfb"
  echo "PASS  Xvfb started on DISPLAY=$DISPLAY"
else
  [[ -n "${DISPLAY:-}" ]] || fail "xvfb-run did not provide DISPLAY"
  echo "PASS  xvfb-run display available (DISPLAY=$DISPLAY)"
fi

printf '{"paths":{"saves_dir":"%s"},"audio":{"enabled":false}}\n' "$SAVES_DIR" >"$CONFIG"

(
  cd "$TMP"
  exec "$BIN" \
    --console "$CONSOLE" \
    --rom "$ROM_PATH" \
    --no-audio \
    --no-gamepad \
    --config "$CONFIG" \
    --log "$LOG" \
    --diagnostics "$DIAG" \
    --screenshot-dir "$SHOTS_DIR"
) >"$STDOUT" 2>"$STDERR" &
APP_PID=$!

deadline=$((SECONDS + STARTUP_TIMEOUT))
while (( SECONDS < deadline )); do
  if ! pid_alive "$APP_PID"; then
    rc=0
    wait "$APP_PID" || rc=$?
    APP_PID=""
    fail "application exited before creating a window (rc=$rc)"
  fi
  WINDOW="$(xdotool search --onlyvisible --name "$WINDOW_TITLE" 2>/dev/null | head -n 1 || true)"
  [[ -n "$WINDOW" ]] && break
  sleep 0.1
done
[[ -n "$WINDOW" ]] || fail "timed out waiting for '$WINDOW_TITLE' window (${STARTUP_TIMEOUT}s)"
echo "PASS  window mapped (id=$WINDOW)"

xdotool windowraise "$WINDOW" >/dev/null 2>&1 || true
for ((i = 0; i < 30; i++)); do
  xdotool windowfocus "$WINDOW" >/dev/null 2>&1 || true
  cur="$(xdotool getwindowfocus 2>/dev/null || true)"
  [[ "$cur" == "$WINDOW" ]] && break
  sleep 0.1
done
if [[ "$(xdotool getwindowfocus 2>/dev/null || true)" != "$WINDOW" ]]; then
  xdotool windowactivate "$WINDOW" >/dev/null 2>&1 || true
  sleep 0.2
fi
sleep 0.8

send_key() {
  if ! xdotool key --clearmodifiers "$1"; then
    fail "xdotool failed to send key $1"
  fi
  sleep "$KEY_DELAY"
}

wait_for_path() {
  local path="$1" timeout="$2" ticks=0
  local max=$((timeout * 10))
  while (( ticks < max )); do
    [[ -s "$path" ]] && return 0
    pid_alive "$APP_PID" || return 1
    sleep 0.1
    ticks=$((ticks + 1))
  done
  return 1
}

send_key F5
wait_for_path "$SAVES_DIR/quicksave.slot" 15 || fail "F5 quick save did not create saves/quicksave.slot"
echo "PASS  F5 quick save created quicksave.slot ($(wc -c <"$SAVES_DIR/quicksave.slot") bytes)"
sleep "$KEY_DELAY"

send_key F9
sleep 0.8
send_key F12
PNG=""
for ((i = 0; i < 150; i++)); do
  PNG="$(find "$SHOTS_DIR" -maxdepth 1 -type f -name '*.png' 2>/dev/null | head -n 1 || true)"
  [[ -n "$PNG" ]] && break
  pid_alive "$APP_PID" || break
  sleep 0.1
done
[[ -n "$PNG" ]] || fail "F12 did not create a PNG in screenshot dir"
sleep 0.4

send_key F2
sleep 0.8
send_key F2
sleep 0.6
send_key Escape

deadline=$((SECONDS + EXIT_TIMEOUT))
while (( SECONDS < deadline )) && pid_alive "$APP_PID"; do
  sleep 0.1
done
if pid_alive "$APP_PID"; then
  xdotool key --clearmodifiers Escape >/dev/null 2>&1 || true
  sleep 1
fi
if pid_alive "$APP_PID" && command -v wmctrl >/dev/null 2>&1; then
  wmctrl -c "$WINDOW_TITLE" >/dev/null 2>&1 || true
  sleep 1
fi
if pid_alive "$APP_PID"; then
  xdotool windowclose "$WINDOW" >/dev/null 2>&1 || true
  sleep 1
fi
pid_alive "$APP_PID" && fail "application did not exit after Escape/window close"
rc=0
wait "$APP_PID" || rc=$?
APP_PID=""
[[ "$rc" -eq 0 ]] || fail "application exited with code $rc"
echo "PASS  application exited cleanly (rc=0)"

[[ -s "$SAVES_DIR/quicksave.slot" ]] || fail "quicksave.slot missing or empty after exit"
[[ -s "$LOG" ]] || fail "log file missing or empty: $LOG"
expected_events=(
  "config: loaded $CONFIG"
  "saves: saved quicksave"
  "saves: loaded quicksave"
  "menu: opened"
  "menu: closed"
  "ui: exit"
)
if [[ "$CONSOLE" == "ds" ]]; then
  expected_events+=(
    "saves: quick save requested"
    "saves: quick load requested"
    "screenshot: saved"
  )
fi
for needle in "${expected_events[@]}"; do
  grep -Fq "$needle" "$LOG" || fail "log missing expected event: $needle"
done
echo "PASS  log events present (quick save/load, hub open/close, exit)"

[[ -s "$DIAG" ]] || fail "diagnostics JSON missing or empty: $DIAG"
diag_info="$(python3 - "$DIAG" "$EXPECTED_CONSOLE" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    report = json.load(f)
assert isinstance(report, dict), "report is not an object"
assert report.get("schema") == "dust.diagnostics.report", f"bad schema: {report.get('schema')!r}"
assert isinstance(report.get("fields"), list) and report["fields"], "missing fields"
fields = {f["key"]: f["value"] for f in report["fields"] if isinstance(f, dict) and "key" in f}
assert fields.get("backend") == "blood_ui", f"bad backend: {fields.get('backend')!r}"
assert fields.get("console") == sys.argv[2], f"bad console: {fields.get('console')!r}"
assert "frame_pacing" in fields, "missing frame_pacing"
print(f"schema={report['schema']} fields={len(report['fields'])}")
PY
)" || fail "diagnostics JSON invalid: $DIAG"
echo "PASS  diagnostics JSON valid ($diag_info)"

png_info="$(python3 - "$PNG" <<'PY'
import struct, sys, zlib
path = sys.argv[1]
with open(path, "rb") as f:
    data = f.read()
assert data[:8] == b"\x89PNG\r\n\x1a\n", "bad PNG signature"
pos = 8
width = height = None
saw_idat = saw_iend = False
idat = bytearray()
while pos + 12 <= len(data):
    n = struct.unpack(">I", data[pos:pos + 4])[0]
    typ = data[pos + 4:pos + 8]
    body = data[pos + 8:pos + 8 + n]
    assert len(body) == n and pos + 12 + n <= len(data), "truncated PNG chunk"
    crc = struct.unpack(">I", data[pos + 8 + n:pos + 12 + n])[0]
    assert (zlib.crc32(typ + body) & 0xFFFFFFFF) == crc, f"bad CRC in {typ!r}"
    if typ == b"IHDR":
        assert n == 13, "bad IHDR length"
        width, height = struct.unpack(">II", body[:8])
        assert width > 0 and height > 0, "bad dimensions"
    elif typ == b"IDAT":
        saw_idat = True
        idat.extend(body)
    elif typ == b"IEND":
        saw_iend = True
        break
    pos += 12 + n
assert width and height and saw_idat and saw_iend, "incomplete PNG"
assert zlib.decompress(bytes(idat)), "empty PNG image data"
print(f"{width}x{height} {len(data)} bytes")
PY
)" || fail "screenshot PNG invalid: $PNG"
echo "PASS  F12 screenshot PNG valid ($png_info)"

echo "RESULT: PASS"
