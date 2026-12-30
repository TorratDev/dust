#!/usr/bin/env bash
# F0a pacing/soak verification harness for dust_desktop_ui.
set -euo pipefail

# Never let inherited presence config enable Discord IPC or fail the run.
unset DUST_DISCORD_CLIENT_ID

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

MAX_SOAK_SECONDS=86400
HEADLESS=0
SAW_HEADLESS=0
MODE="windowed"
ROM_PATH="target/roms/homebrew_ds_3d.nds"
FRAMES=600
RUNS=1
SOAK_SECONDS=""
SAW_SOAK_SECONDS=0
SOAK_MODE=0
SKIP_BUILD=0
MAX_P99_MS=""
SAW_MAX_P99_MS=0
MAX_INPUT_P99_MS=""
SAW_MAX_INPUT_P99_MS=0
MIN_CADENCE_PCT=""
SAW_MIN_CADENCE_PCT=0
REQUIRE_AUDIO=0
MAX_AUDIO_UNDERRUNS=""
SAW_MAX_AUDIO_UNDERRUNS=0
MAX_AUDIO_LATENCY_MS=""
SAW_MAX_AUDIO_LATENCY_MS=0
SAW_NO_AUDIO=0
RSS_GROWTH_WARN_MB=20
EXTRA_ARGS=()

usage() {
  cat <<'EOF'
usage: tools/soak_desktop_ui.sh [options]

  --headless               Run the soak in headless mode (default: windowed).
  --windowed               Run the soak with a window (default).
  --rom <path>             ROM to soak (default: target/roms/homebrew_ds_3d.nds).
  --frames N               Frames per run (default: 600).
  --soak-seconds S         Run interactive soak for S seconds (implies --windowed; prints DESKTOP_UI_SOAK).
  --runs R                 Number of timed runs (default: 1).
  --skip-build             Reuse target/dust-desktop-ui without compiling.
  --no-audio               Forward --no-audio to desktop_ui.
  --no-gamepad             Forward --no-gamepad to desktop_ui.
  --max-p99-ms MS          Fail if wall p99 exceeds MS (default: report only).
  --max-input-p99-ms MS    Fail if input-to-present p99 exceeds MS (default: report only).
  --min-cadence-pct PCT    Fail if target_cadence_pct is below PCT (default: report only).
  --require-audio          Fail if audio_stats is empty/missing or malformed (audio not opened).
  --max-audio-underruns N  Fail if audio underruns > N (soak mode only; requires audio).
  --max-audio-latency-ms MS Fail if audio latency_ms > MS (integer; soak mode only; requires audio).
  -h, --help               Show this help.

Always runs one headless baseline with the same ROM/frames and compares each
run's fb_hash against it. Reports PASS/WARN/FAIL (WARN exits 0, FAIL exits 1).
Note: --bench-frames does not sleep frame pacing, so wall/FPS are unpaced
throughput and target_cadence_pct is synthetic, not interactive cadence.
With --soak-seconds S, runs the real interactive loop for S seconds instead,
skips the headless baseline/hash parity, parses DESKTOP_UI_SOAK and applies
--max-p99-ms/--max-input-p99-ms/--min-cadence-pct to
wall_p99_ns/input_to_present_p99_ns/cadence_pct. --headless cannot be combined
with --soak-seconds, and --max-input-p99-ms requires --soak-seconds. Audio gate
options (--require-audio/--max-audio-underruns/--max-audio-latency-ms) also
require --soak-seconds and cannot be combined with --no-audio. They fail if
audio_stats is empty/missing (audio not enabled/opened); empty audio_stats is
valid only when no audio gate option is passed. --require-audio checks for
non-empty, parseable audio_stats, not a positive queued frame count.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --headless)
      HEADLESS=1
      SAW_HEADLESS=1
      MODE="headless"
      shift
      ;;
    --windowed)
      HEADLESS=0
      MODE="windowed"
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
    --frames)
      [[ $# -ge 2 ]] || { echo "error: missing value for --frames" >&2; exit 1; }
      FRAMES="$2"
      shift 2
      ;;
    --frames=*)
      FRAMES="${1#--frames=}"
      shift
      ;;
    --runs)
      [[ $# -ge 2 ]] || { echo "error: missing value for --runs" >&2; exit 1; }
      RUNS="$2"
      shift 2
      ;;
    --runs=*)
      RUNS="${1#--runs=}"
      shift
      ;;
    --soak-seconds)
      [[ $# -ge 2 ]] || { echo "error: missing value for --soak-seconds" >&2; exit 1; }
      SOAK_SECONDS="$2"
      SAW_SOAK_SECONDS=1
      shift 2
      ;;
    --soak-seconds=*)
      SOAK_SECONDS="${1#--soak-seconds=}"
      SAW_SOAK_SECONDS=1
      shift
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --no-audio)
      SAW_NO_AUDIO=1
      EXTRA_ARGS+=("$1")
      shift
      ;;
    --no-gamepad)
      EXTRA_ARGS+=("$1")
      shift
      ;;
    --require-audio)
      REQUIRE_AUDIO=1
      shift
      ;;
    --max-audio-underruns)
      [[ $# -ge 2 ]] || { echo "error: missing value for --max-audio-underruns" >&2; exit 1; }
      MAX_AUDIO_UNDERRUNS="$2"
      SAW_MAX_AUDIO_UNDERRUNS=1
      shift 2
      ;;
    --max-audio-underruns=*)
      MAX_AUDIO_UNDERRUNS="${1#--max-audio-underruns=}"
      SAW_MAX_AUDIO_UNDERRUNS=1
      shift
      ;;
    --max-audio-latency-ms)
      [[ $# -ge 2 ]] || { echo "error: missing value for --max-audio-latency-ms" >&2; exit 1; }
      MAX_AUDIO_LATENCY_MS="$2"
      SAW_MAX_AUDIO_LATENCY_MS=1
      shift 2
      ;;
    --max-audio-latency-ms=*)
      MAX_AUDIO_LATENCY_MS="${1#--max-audio-latency-ms=}"
      SAW_MAX_AUDIO_LATENCY_MS=1
      shift
      ;;
    --max-p99-ms)
      [[ $# -ge 2 ]] || { echo "error: missing value for --max-p99-ms" >&2; exit 1; }
      MAX_P99_MS="$2"
      SAW_MAX_P99_MS=1
      shift 2
      ;;
    --max-p99-ms=*)
      MAX_P99_MS="${1#--max-p99-ms=}"
      SAW_MAX_P99_MS=1
      shift
      ;;
    --max-input-p99-ms)
      [[ $# -ge 2 ]] || { echo "error: missing value for --max-input-p99-ms" >&2; exit 1; }
      MAX_INPUT_P99_MS="$2"
      SAW_MAX_INPUT_P99_MS=1
      shift 2
      ;;
    --max-input-p99-ms=*)
      MAX_INPUT_P99_MS="${1#--max-input-p99-ms=}"
      SAW_MAX_INPUT_P99_MS=1
      shift
      ;;
    --min-cadence-pct)
      [[ $# -ge 2 ]] || { echo "error: missing value for --min-cadence-pct" >&2; exit 1; }
      MIN_CADENCE_PCT="$2"
      SAW_MIN_CADENCE_PCT=1
      shift 2
      ;;
    --min-cadence-pct=*)
      MIN_CADENCE_PCT="${1#--min-cadence-pct=}"
      SAW_MIN_CADENCE_PCT=1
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

if [[ -z "$ROM_PATH" ]]; then
  echo "error: --rom must not be empty" >&2
  exit 1
fi
if ! [[ "$FRAMES" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --frames must be a positive integer (got '$FRAMES')" >&2
  exit 1
fi
if ! [[ "$RUNS" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --runs must be a positive integer (got '$RUNS')" >&2
  exit 1
fi
if [[ "$SAW_SOAK_SECONDS" -eq 1 || -n "$SOAK_SECONDS" ]]; then
  if ! [[ "$SOAK_SECONDS" =~ ^[1-9][0-9]*$ ]]; then
    echo "error: --soak-seconds must be a positive integer (got '$SOAK_SECONDS')" >&2
    exit 1
  fi
  if [[ ${#SOAK_SECONDS} -gt 5 ]] || (( 10#$SOAK_SECONDS > MAX_SOAK_SECONDS )); then
    echo "error: --soak-seconds must be <= $MAX_SOAK_SECONDS (got '$SOAK_SECONDS')" >&2
    exit 1
  fi
  if [[ "$SAW_HEADLESS" -eq 1 || "$HEADLESS" -eq 1 ]]; then
    echo "error: --soak-seconds cannot be combined with --headless" >&2
    exit 1
  fi
  SOAK_MODE=1
fi
if [[ "$SAW_MAX_P99_MS" -eq 1 || -n "$MAX_P99_MS" ]]; then
  if ! [[ "$MAX_P99_MS" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "error: --max-p99-ms must be non-negative number (got '$MAX_P99_MS')" >&2
    exit 1
  fi
fi
if [[ "$SAW_MAX_INPUT_P99_MS" -eq 1 || -n "$MAX_INPUT_P99_MS" ]]; then
  if [[ "$SOAK_MODE" -ne 1 ]]; then
    echo "error: --max-input-p99-ms requires --soak-seconds (bench mode has no input-to-present metrics)" >&2
    exit 1
  fi
  if ! [[ "$MAX_INPUT_P99_MS" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "error: --max-input-p99-ms must be non-negative number (got '$MAX_INPUT_P99_MS')" >&2
    exit 1
  fi
fi
if [[ "$SAW_MIN_CADENCE_PCT" -eq 1 || -n "$MIN_CADENCE_PCT" ]]; then
  if ! [[ "$MIN_CADENCE_PCT" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    echo "error: --min-cadence-pct must be a non-negative number (got '$MIN_CADENCE_PCT')" >&2
    exit 1
  fi
fi
if [[ "$SAW_MAX_AUDIO_UNDERRUNS" -eq 1 || "$SAW_MAX_AUDIO_LATENCY_MS" -eq 1 \
  || "$REQUIRE_AUDIO" -eq 1 ]]; then
  if [[ "$SOAK_MODE" -ne 1 ]]; then
    echo "error: audio gates require --soak-seconds (bench mode has no audio_stats)" >&2
    exit 1
  fi
  if [[ "$SAW_NO_AUDIO" -eq 1 ]]; then
    echo "error: --no-audio cannot be combined with audio gates (--require-audio/--max-audio-underruns/--max-audio-latency-ms)" >&2
    exit 1
  fi
  if [[ "$SAW_MAX_AUDIO_UNDERRUNS" -eq 1 ]] && ! [[ "$MAX_AUDIO_UNDERRUNS" =~ ^[0-9]+$ ]]; then
    echo "error: --max-audio-underruns must be a non-negative integer (got '$MAX_AUDIO_UNDERRUNS')" >&2
    exit 1
  fi
  if [[ "$SAW_MAX_AUDIO_LATENCY_MS" -eq 1 ]] && ! [[ "$MAX_AUDIO_LATENCY_MS" =~ ^[0-9]+$ ]]; then
    echo "error: --max-audio-latency-ms must be a non-negative integer (got '$MAX_AUDIO_LATENCY_MS')" >&2
    exit 1
  fi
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

if [[ "$HEADLESS" -eq 0 && -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]]; then
  echo "error: windowed mode needs DISPLAY or WAYLAND_DISPLAY (try --headless or xvfb-run -a)" >&2
  exit 1
fi

# Prefer the verified Blood 0.0.26 toolchain when present; otherwise use blood from PATH.
BLOOD026="${BLOOD_026_BIN:-}"
if [[ -z "$BLOOD026" ]]; then
  if [[ -x /tmp/opencode/bloodtc/.toolchain/0.0.26/blood ]]; then
    BLOOD026=/tmp/opencode/bloodtc/.toolchain/0.0.26/blood
    BLOOD_STD_STORE="${BLOOD_STD_STORE:-/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store}"
  else
    BLOOD026="$(command -v blood || true)"
  fi
fi
if [[ -n "${BLOOD_STD_STORE:-}" ]]; then
  export BLOOD_STD_STORE
fi
export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"

# Linux UI host toolchain: use the local Clang 19/wgpu-native wrapper when present.
if [[ -z "${BLOOD_CC:-}" && -x /tmp/opencode/llvm/bin/wgpu-clang ]]; then
  export BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
fi
if [[ -x /tmp/opencode/llvm/bin/wasm-ld ]]; then
  case ":$PATH:" in
    *":/tmp/opencode/llvm/bin:"*) ;;
    *) export PATH="/tmp/opencode/llvm/bin:$PATH" ;;
  esac
fi
for pc in /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu/pkgconfig /tmp/opencode/sysroot/usr/share/pkgconfig; do
  if [[ -d "$pc" ]]; then
    case ":${PKG_CONFIG_PATH:-}:" in
      *":$pc:"*) ;;
      *) PKG_CONFIG_PATH="$pc${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" ;;
    esac
  fi
done
export PKG_CONFIG_PATH
if [[ -d /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu ]]; then
  export LD_LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
fi

BIN="${DUST_DESKTOP_UI_BIN:-$ROOT/target/dust-desktop-ui}"
if [[ "$BIN" != /* ]]; then
  BIN="$ROOT/$BIN"
fi
if [[ -n "${SOAK_DESKTOP_UI_TIMEOUT+x}" ]]; then
  if ! [[ "$SOAK_DESKTOP_UI_TIMEOUT" =~ ^[1-9][0-9]*$ ]]; then
    echo "error: SOAK_DESKTOP_UI_TIMEOUT must be a positive integer (got '$SOAK_DESKTOP_UI_TIMEOUT')" >&2
    exit 1
  fi
  TIMEOUT="$SOAK_DESKTOP_UI_TIMEOUT"
elif [[ "$SOAK_MODE" -eq 1 ]]; then
  TIMEOUT=$((SOAK_SECONDS + 60))
else
  TIMEOUT=300
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  if [[ -z "$BLOOD026" || ! -x "$BLOOD026" ]]; then
    echo "error: Blood compiler not found (set BLOOD_026_BIN or PATH)" >&2
    exit 1
  fi
  echo "==> Using $("$BLOOD026" --version 2>&1 | head -n 1)" >&2
  echo "==> Building dust_desktop_ui" >&2
  mkdir -p "$ROOT/target"
  "$BLOOD026" build dust_desktop_ui.main --release --opt 3 --lto full -o "$BIN" >&2
fi

if [[ ! -x "$BIN" ]]; then
  echo "error: dust_desktop_ui binary missing or not executable: $BIN" >&2
  echo "hint: build dust_desktop_ui (without --skip-build) first" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/soak-desktop-ui.XXXXXX")"
TMP_DIR="$(cd "$TMP_DIR" && pwd -P)"
trap 'rm -rf "$TMP_DIR"' EXIT

normalize_hash() {
  tr 'A-F' 'a-f' | sed -E 's/^0x//'
}

ns_to_ms() {
  LC_ALL=C awk -v ns="$1" 'BEGIN { printf "%.3f", ns / 1000000.0 }'
}

declare -A B=()
LAST_BENCH_LINE=""
parse_bench() {
  local out_file="$1"
  local line tok
  local -a tokens=()
  line="$(grep '^DESKTOP_UI_BENCH ' "$out_file" | tail -n 1 || true)"
  [[ -n "$line" ]] || return 1
  B=()
  read -r -a tokens <<< "$line" || return 1
  for tok in "${tokens[@]}"; do
    case "$tok" in
      *=*) B["${tok%%=*}"]="${tok#*=}" ;;
    esac
  done
  [[ -n "${B[fb_hash]:-}" && -n "${B[wall_ms_per_frame]:-}" && -n "${B[wall_p99_ns]:-}" ]] || return 1
  LAST_BENCH_LINE="$line"
  return 0
}

run_ui() {
  local mode="$1"
  local out_file="$2"
  local time_file="$3"
  local -a args=(--rom "$ROM_PATH" --bench-frames "$FRAMES")
  if [[ "$mode" == "headless" ]]; then
    args=(--headless "${args[@]}")
  fi
  if [[ ${#EXTRA_ARGS[@]} -gt 0 ]]; then
    args+=("${EXTRA_ARGS[@]}")
  fi
  local -a runner=()
  if [[ -x /usr/bin/time ]]; then
    runner=(/usr/bin/time -v -o "$time_file")
  fi
  local rc=0
  if command -v timeout >/dev/null 2>&1; then
    timeout "$TIMEOUT" "${runner[@]}" "$BIN" "${args[@]}" >"$out_file" 2>&1 || rc=$?
  else
    "${runner[@]}" "$BIN" "${args[@]}" >"$out_file" 2>&1 || rc=$?
  fi
  return "$rc"
}

read_rss_kb() {
  local time_file="$1"
  [[ -s "$time_file" ]] || return 1
  local kb
  kb="$(sed -n 's/.*Maximum resident set size (kbytes):[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$time_file" | tail -n 1)"
  [[ -n "$kb" ]] || return 1
  printf '%s\n' "$kb"
}

kb_to_mb() {
  LC_ALL=C awk -v kb="$1" 'BEGIN { printf "%.2f", kb / 1024.0 }'
}

fps_from_wall_ms() {
  LC_ALL=C awk -v w="$1" 'BEGIN { if ((w + 0) > 0) printf "%.2f", 1000.0 / (w + 0); else printf "0.00" }'
}

parse_audio_stats() {
  local raw="$1"
  local tok key val
  local -a tokens=()
  A=()
  AUDIO_PARSE_ERROR=""
  [[ -n "$raw" ]] || return 0
  read -r -a tokens <<< "$raw" || { AUDIO_PARSE_ERROR="malformed audio_stats"; return 1; }
  [[ ${#tokens[@]} -gt 0 ]] || { AUDIO_PARSE_ERROR="audio_stats has no fields"; return 1; }
  for tok in "${tokens[@]}"; do
    if [[ "$tok" != *=* ]]; then
      AUDIO_PARSE_ERROR="malformed token '$tok' in audio_stats"
      return 1
    fi
    key="${tok%%=*}"
    val="${tok#*=}"
    if [[ -z "$key" || -z "$val" ]]; then
      AUDIO_PARSE_ERROR="empty key or value in audio_stats token '$tok'"
      return 1
    fi
    case "$key" in
      frames)
        [[ "$val" =~ ^[0-9]+/[0-9]+$ ]] || { AUDIO_PARSE_ERROR="invalid frames '$val' (expected N/M)"; return 1; }
        ;;
      underruns|overflows|dropped|latency_ms|rate)
        [[ "$val" =~ ^[0-9]+$ ]] || { AUDIO_PARSE_ERROR="invalid $key '$val' (expected non-negative integer)"; return 1; }
        ;;
      volume_milli|drift_ppm)
        [[ "$val" =~ ^-?[0-9]+$ ]] || { AUDIO_PARSE_ERROR="invalid $key '$val' (expected integer)"; return 1; }
        ;;
      muted|paused|fast_forward)
        [[ "$val" =~ ^[01]$ ]] || { AUDIO_PARSE_ERROR="invalid $key '$val' (expected 0 or 1)"; return 1; }
        ;;
      *)
        AUDIO_PARSE_ERROR="unknown field '$key' in audio_stats"
        return 1
        ;;
    esac
    A["$key"]="$val"
  done
  return 0
}

parse_soak_line() {
  local out_file="$1"
  local line tok clean rest
  local -a tokens=()
  SOAK_PARSE_ERROR=""
  line="$(grep '^DESKTOP_UI_SOAK ' "$out_file" | tail -n 1 || true)"
  [[ -n "$line" ]] || return 1
  [[ "$line" == *' audio_stats="'*'"' ]] || return 1
  SOAK=()
  clean="${line%% audio_stats=*}"
  read -r -a tokens <<< "$clean" || return 1
  for tok in "${tokens[@]}"; do
    case "$tok" in
      *=*) SOAK["${tok%%=*}"]="${tok#*=}" ;;
    esac
  done
  rest="${line#* audio_stats=}"
  rest="${rest#\"}"
  rest="${rest%\"}"
  SOAK["audio_stats"]="$rest"
  [[ -n "${SOAK[backend]:-}" && -n "${SOAK[rom]:-}" ]] || return 1
  [[ -n "${SOAK[frames]:-}" && -n "${SOAK[duration_ms]:-}" \
    && -n "${SOAK[target_interval_ns]:-}" \
    && -n "${SOAK[wall_ms_per_frame]:-}" && -n "${SOAK[wall_p50_ns]:-}" \
    && -n "${SOAK[wall_p99_ns]:-}" \
    && -n "${SOAK[fps_p50]:-}" && -n "${SOAK[fps_p99]:-}" && -n "${SOAK[fps_mean]:-}" \
    && -n "${SOAK[on_target_frames]:-}" && -n "${SOAK[dropped_frames]:-}" \
    && -n "${SOAK[cadence_pct]:-}" \
    && -n "${SOAK[present_p50_ns]:-}" && -n "${SOAK[present_p99_ns]:-}" ]] || return 1
  [[ "${SOAK[frames]}" =~ ^[1-9][0-9]*$ ]] || return 1
  [[ "${SOAK[duration_ms]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[target_interval_ns]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[wall_ms_per_frame]}" =~ ^[0-9]+([.][0-9]+)?$ ]] || return 1
  [[ "${SOAK[wall_p50_ns]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[wall_p99_ns]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[fps_p50]}" =~ ^[0-9]+([.][0-9]+)?$ ]] || return 1
  [[ "${SOAK[fps_p99]}" =~ ^[0-9]+([.][0-9]+)?$ ]] || return 1
  [[ "${SOAK[fps_mean]}" =~ ^[0-9]+([.][0-9]+)?$ ]] || return 1
  [[ "${SOAK[on_target_frames]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[dropped_frames]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[cadence_pct]}" =~ ^[0-9]+([.][0-9]+)?$ ]] || return 1
  [[ "${SOAK[present_p50_ns]}" =~ ^[0-9]+$ ]] || return 1
  [[ "${SOAK[present_p99_ns]}" =~ ^[0-9]+$ ]] || return 1
  if [[ -n "${SOAK[input_to_present_samples]+x}" \
    || -n "${SOAK[input_to_present_p50_ns]+x}" \
    || -n "${SOAK[input_to_present_p99_ns]+x}" ]]; then
    [[ -n "${SOAK[input_to_present_samples]+x}" \
      && -n "${SOAK[input_to_present_p50_ns]+x}" \
      && -n "${SOAK[input_to_present_p99_ns]+x}" ]] || return 1
    [[ "${SOAK[input_to_present_samples]}" =~ ^[0-9]+$ ]] || return 1
    [[ "${SOAK[input_to_present_p50_ns]}" =~ ^[0-9]+$ ]] || return 1
    [[ "${SOAK[input_to_present_p99_ns]}" =~ ^[0-9]+$ ]] || return 1
  fi
  if ! parse_audio_stats "${SOAK[audio_stats]}"; then
    SOAK_PARSE_ERROR="$AUDIO_PARSE_ERROR"
    return 1
  fi
  LAST_SOAK_LINE="$line"
  return 0
}

run_soak_ui() {
  local out_file="$1"
  local time_file="$2"
  local log_file="$3"
  local run_dir="$4"
  local -a args=(--rom "$ROM_PATH" --soak-seconds "$SOAK_SECONDS" --log "$log_file" --no-presence)
  if [[ ${#EXTRA_ARGS[@]} -gt 0 ]]; then
    args+=("${EXTRA_ARGS[@]}")
  fi
  local -a runner=()
  if [[ -x /usr/bin/time ]]; then
    runner=(/usr/bin/time -v -o "$time_file")
  fi
  local rc=0
  (
    export XDG_CONFIG_HOME="$run_dir/xdg-config"
    export HOME="$run_dir/home"
    mkdir -p "$XDG_CONFIG_HOME" "$HOME" "$run_dir/cwd"
    cd "$run_dir/cwd"
    if command -v timeout >/dev/null 2>&1; then
      timeout "$TIMEOUT" "${runner[@]}" "$BIN" "${args[@]}"
    else
      "${runner[@]}" "$BIN" "${args[@]}"
    fi
  ) >"$out_file" 2>&1 || rc=$?
  return "$rc"
}

if [[ "$SOAK_MODE" -eq 1 ]]; then
  declare -A SOAK=() A=()
  LAST_SOAK_LINE=""
  AUDIO_PARSE_ERROR=""
  SOAK_PARSE_ERROR=""
  declare -a S_BACKEND=() S_FRAMES=() S_DURATION=() S_WALL=() S_WALL_P50=() S_WALL_P99=() \
    S_FPS_P50=() S_FPS_P99=() S_FPS_MEAN=() S_CADENCE=() S_ON_TARGET=() S_DROPPED=() \
    S_PRESENT_P50=() S_PRESENT_P99=() S_INPUT_SAMPLES=() S_INPUT_P50=() \
    S_AUDIO=() S_RSS_MB=() S_RSS_KB=()
  FAIL_REASONS=()
  WARN_REASONS=()

  for ((i = 1; i <= RUNS; i++)); do
    run_dir="$TMP_DIR/soak-run-${i}"
    out_file="$TMP_DIR/soak-${i}.out"
    time_file="$TMP_DIR/soak-${i}.time"
    log_file="$run_dir/soak.log"
    rc=0
    run_soak_ui "$out_file" "$time_file" "$log_file" "$run_dir" || rc=$?
    if [[ "$rc" -ne 0 ]]; then
      FAIL_REASONS+=("run $i: command failed (rc=$rc)")
      S_BACKEND+=("-"); S_FRAMES+=("-"); S_DURATION+=("-"); S_WALL+=("-")
      S_WALL_P50+=("-"); S_WALL_P99+=("-"); S_FPS_P50+=("-"); S_FPS_P99+=("-")
      S_FPS_MEAN+=("-"); S_CADENCE+=("-"); S_ON_TARGET+=("-"); S_DROPPED+=("-")
      S_PRESENT_P50+=("-"); S_PRESENT_P99+=("-"); S_INPUT_SAMPLES+=("-")
      S_INPUT_P50+=("-"); S_AUDIO+=("-")
      S_RSS_MB+=("-"); S_RSS_KB+=("")
      continue
    fi
    if ! parse_soak_line "$out_file"; then
      FAIL_REASONS+=("run $i: no complete DESKTOP_UI_SOAK line${SOAK_PARSE_ERROR:+ ($SOAK_PARSE_ERROR)}")
      S_BACKEND+=("-"); S_FRAMES+=("-"); S_DURATION+=("-"); S_WALL+=("-")
      S_WALL_P50+=("-"); S_WALL_P99+=("-"); S_FPS_P50+=("-"); S_FPS_P99+=("-")
      S_FPS_MEAN+=("-"); S_CADENCE+=("-"); S_ON_TARGET+=("-"); S_DROPPED+=("-")
      S_PRESENT_P50+=("-"); S_PRESENT_P99+=("-"); S_INPUT_SAMPLES+=("-")
      S_INPUT_P50+=("-"); S_AUDIO+=("-")
      S_RSS_MB+=("-"); S_RSS_KB+=("")
      continue
    fi

    backend="${SOAK[backend]:-?}"
    frames_seen="${SOAK[frames]:-?}"
    duration_ms="${SOAK[duration_ms]:-?}"
    wall_ms="${SOAK[wall_ms_per_frame]}"
    wall_p50="$(ns_to_ms "${SOAK[wall_p50_ns]:-0}")"
    wall_p99="$(ns_to_ms "${SOAK[wall_p99_ns]:-0}")"
    fps_p50="${SOAK[fps_p50]:-?}"
    fps_p99="${SOAK[fps_p99]:-?}"
    fps_mean="${SOAK[fps_mean]:-?}"
    cadence="${SOAK[cadence_pct]:-?}"
    on_target="${SOAK[on_target_frames]:-?}"
    dropped="${SOAK[dropped_frames]:-?}"
    present_p50="$(ns_to_ms "${SOAK[present_p50_ns]:-0}")"
    present_p99="$(ns_to_ms "${SOAK[present_p99_ns]:-0}")"
    input_samples="-"
    input_p50="-"
    input_p99="-"
    if [[ -n "${SOAK[input_to_present_samples]:-}" ]]; then
      input_samples="${SOAK[input_to_present_samples]}"
      input_p50="$(ns_to_ms "${SOAK[input_to_present_p50_ns]:-0}")"
      input_p99="$(ns_to_ms "${SOAK[input_to_present_p99_ns]:-0}")"
    fi
    audio="${SOAK[audio_stats]-?}"
    audio_raw="$audio"
    rss_kb="$(read_rss_kb "$time_file" || true)"
    rss_mb="-"
    if [[ -n "$rss_kb" ]]; then rss_mb="$(kb_to_mb "$rss_kb")"; fi

    if [[ ! "$frames_seen" =~ ^[1-9][0-9]*$ ]]; then
      FAIL_REASONS+=("run $i: soak exited early or produced no frames (frames=$frames_seen)")
    fi
    if awk -v d="$duration_ms" -v s="$SOAK_SECONDS" 'BEGIN { min = s * 1000.0 - 1000.0; pct = s * 950.0; if (pct > min) min = pct; exit !((d + 0) < min) }'; then
      FAIL_REASONS+=("run $i: soak duration ${duration_ms} ms is too short for ${SOAK_SECONDS}s")
    fi
    if awk -v d="$duration_ms" -v s="$SOAK_SECONDS" -v t="$TIMEOUT" 'BEGIN { lim = s * 1000.0 + 5000.0; if (t * 1000.0 < lim) lim = t * 1000.0; exit !((d + 0) > lim) }'; then
      FAIL_REASONS+=("run $i: soak duration ${duration_ms} ms is too long for ${SOAK_SECONDS}s (timeout ${TIMEOUT}s)")
    fi
    if awk -v t="${SOAK[target_interval_ns]}" 'BEGIN { exit !((t + 0) <= 0) }'; then
      FAIL_REASONS+=("run $i: target_interval_ns must be positive (got ${SOAK[target_interval_ns]})")
    fi

    if [[ -n "$MAX_P99_MS" ]] && \
      awk -v ns="${SOAK[wall_p99_ns]}" -v t="$MAX_P99_MS" 'BEGIN { exit !((ns + 0) > (t + 0) * 1000000.0) }'; then
      FAIL_REASONS+=("run $i: wall p99 ${wall_p99} ms > ${MAX_P99_MS} ms")
    fi
    if [[ -n "$MIN_CADENCE_PCT" ]] && \
      awk -v c="$cadence" -v m="$MIN_CADENCE_PCT" 'BEGIN { exit !((c + 0) < (m + 0)) }'; then
      FAIL_REASONS+=("run $i: cadence ${cadence}% < ${MIN_CADENCE_PCT}%")
    fi
    if [[ -n "$MAX_INPUT_P99_MS" ]]; then
      if [[ -z "${SOAK[input_to_present_p99_ns]:-}" ]]; then
        FAIL_REASONS+=("run $i: input_to_present_p99_ns missing (required by --max-input-p99-ms)")
      elif awk -v ns="${SOAK[input_to_present_p99_ns]}" -v t="$MAX_INPUT_P99_MS" 'BEGIN { exit !((ns + 0) > (t + 0) * 1000000.0) }'; then
        FAIL_REASONS+=("run $i: input-to-present p99 ${input_p99} ms > ${MAX_INPUT_P99_MS} ms")
      fi
    fi
    if [[ "$REQUIRE_AUDIO" -eq 1 || "$SAW_MAX_AUDIO_UNDERRUNS" -eq 1 \
      || "$SAW_MAX_AUDIO_LATENCY_MS" -eq 1 ]]; then
      if [[ -z "$audio_raw" ]]; then
        FAIL_REASONS+=("run $i: audio_stats missing or empty (audio not enabled/opened; required by audio gate)")
      else
        if [[ "$SAW_MAX_AUDIO_UNDERRUNS" -eq 1 ]]; then
          if [[ -z "${A[underruns]:-}" ]]; then
            FAIL_REASONS+=("run $i: audio_stats missing underruns (required by --max-audio-underruns)")
          elif awk -v u="${A[underruns]}" -v m="$MAX_AUDIO_UNDERRUNS" 'BEGIN { exit !((u + 0) > (m + 0)) }'; then
            FAIL_REASONS+=("run $i: audio underruns ${A[underruns]} > ${MAX_AUDIO_UNDERRUNS}")
          fi
        fi
        if [[ "$SAW_MAX_AUDIO_LATENCY_MS" -eq 1 ]]; then
          if [[ -z "${A[latency_ms]:-}" ]]; then
            FAIL_REASONS+=("run $i: audio_stats missing latency_ms (required by --max-audio-latency-ms)")
          elif awk -v l="${A[latency_ms]}" -v m="$MAX_AUDIO_LATENCY_MS" 'BEGIN { exit !((l + 0) > (m + 0)) }'; then
            FAIL_REASONS+=("run $i: audio latency ${A[latency_ms]} ms > ${MAX_AUDIO_LATENCY_MS} ms")
          fi
        fi
      fi
    fi

    S_BACKEND+=("$backend"); S_FRAMES+=("$frames_seen"); S_DURATION+=("$duration_ms")
    S_WALL+=("$wall_ms"); S_WALL_P50+=("$wall_p50"); S_WALL_P99+=("$wall_p99")
    S_FPS_P50+=("$fps_p50"); S_FPS_P99+=("$fps_p99"); S_FPS_MEAN+=("$fps_mean")
    S_CADENCE+=("$cadence"); S_ON_TARGET+=("$on_target"); S_DROPPED+=("$dropped")
    S_PRESENT_P50+=("$present_p50"); S_PRESENT_P99+=("$present_p99")
    S_INPUT_SAMPLES+=("$input_samples")
    if [[ "$input_p50" == "-" ]]; then
      S_INPUT_P50+=("-")
    else
      S_INPUT_P50+=("$input_p50/$input_p99")
    fi
    S_AUDIO+=("$audio")
    S_RSS_MB+=("$rss_mb"); S_RSS_KB+=("$rss_kb")
  done

  if [[ "$RUNS" -gt 1 ]]; then
    first_rss="${S_RSS_KB[0]}"
    last_rss="${S_RSS_KB[$((RUNS - 1))]}"
    if [[ "$first_rss" =~ ^[0-9]+$ && "$last_rss" =~ ^[0-9]+$ ]]; then
      growth_mb="$(LC_ALL=C awk -v a="$first_rss" -v b="$last_rss" 'BEGIN { printf "%.2f", (b - a) / 1024.0 }')"
      if awk -v g="$growth_mb" -v t="$RSS_GROWTH_WARN_MB" 'BEGIN { exit !((g + 0) > (t + 0)) }'; then
        WARN_REASONS+=("RSS grew ${growth_mb} MB from run 1 to run $RUNS (> ${RSS_GROWTH_WARN_MB} MB)")
      fi
    fi
  fi

  echo "==> F0a desktop UI soak"
  echo "rom: $ROM_PATH"
  echo "mode: soak | seconds: $SOAK_SECONDS | runs: $RUNS | timeout: ${TIMEOUT}s"
  echo
  echo "| run | backend | frames | duration ms | wall ms/f | wall p50/p99 ms | FPS p50/p99/mean | cadence % | on-target/dropped | present p50/p99 ms | input->present n | input->present p50/p99 ms | audio | RSS MB |"
  echo "|---:|---|---:|---:|---:|---|---:|---:|---|---:|---:|---|---:|---|---:|"
  for ((i = 0; i < RUNS; i++)); do
    printf '| %d | %s | %s | %s | %s | %s/%s | %s/%s/%s | %s | %s/%s | %s/%s | %s | %s | %s | %s |\n' \
      "$((i + 1))" "${S_BACKEND[$i]}" "${S_FRAMES[$i]}" "${S_DURATION[$i]}" \
      "${S_WALL[$i]}" "${S_WALL_P50[$i]}" "${S_WALL_P99[$i]}" \
      "${S_FPS_P50[$i]}" "${S_FPS_P99[$i]}" "${S_FPS_MEAN[$i]}" \
      "${S_CADENCE[$i]}" "${S_ON_TARGET[$i]}" "${S_DROPPED[$i]}" \
      "${S_PRESENT_P50[$i]}" "${S_PRESENT_P99[$i]}" "${S_INPUT_SAMPLES[$i]}" \
      "${S_INPUT_P50[$i]}" "${S_AUDIO[$i]}" "${S_RSS_MB[$i]}"
  done
  echo
  if [[ "$RUNS" -gt 1 && -n "${S_RSS_KB[0]:-}" && -n "${S_RSS_KB[$((RUNS - 1))]:-}" && "${S_RSS_KB[0]}" =~ ^[0-9]+$ && "${S_RSS_KB[$((RUNS - 1))]}" =~ ^[0-9]+$ ]]; then
    echo "RSS growth run 1 -> run $RUNS: $(LC_ALL=C awk -v a="${S_RSS_KB[0]}" -v b="${S_RSS_KB[$((RUNS - 1))]}" 'BEGIN { printf "%+.2f", (b - a) / 1024.0 }') MB (warn > ${RSS_GROWTH_WARN_MB} MB)"
  fi
  if [[ ${#WARN_REASONS[@]} -gt 0 ]]; then
    for reason in "${WARN_REASONS[@]}"; do echo "WARN: $reason"; done
  fi
  if [[ ${#FAIL_REASONS[@]} -gt 0 ]]; then
    for reason in "${FAIL_REASONS[@]}"; do echo "FAIL: $reason"; done
  fi
  STATUS="PASS"
  if [[ ${#FAIL_REASONS[@]} -gt 0 ]]; then
    STATUS="FAIL"
  elif [[ ${#WARN_REASONS[@]} -gt 0 ]]; then
    STATUS="WARN"
  fi
  echo "RESULT: $STATUS"
  if [[ "$STATUS" == "FAIL" ]]; then
    exit 1
  fi
  exit 0
fi

FAIL_REASONS=()
WARN_REASONS=()

# Headless baseline (also provides parity oracle for windowed runs).
BASE_OUT="$TMP_DIR/baseline.out"
BASE_TIME="$TMP_DIR/baseline.time"
BASE_RC=0
run_ui headless "$BASE_OUT" "$BASE_TIME" || BASE_RC=$?
if [[ "$BASE_RC" -ne 0 ]]; then
  echo "error: headless baseline failed (rc=$BASE_RC, timeout=${TIMEOUT}s):" >&2
  tail -n 20 "$BASE_OUT" >&2 || true
  echo "RESULT: FAIL (headless baseline failed)"
  exit 1
fi
if ! parse_bench "$BASE_OUT"; then
  echo "error: headless baseline emitted no complete DESKTOP_UI_BENCH line:" >&2
  tail -n 20 "$BASE_OUT" >&2 || true
  echo "RESULT: FAIL (headless baseline parse failed)"
  exit 1
fi
BASE_HASH="$(printf '%s' "${B[fb_hash]}" | normalize_hash)"
BASE_BACKEND="${B[backend]:-?}"
BASE_FRAMES="${B[frames]:-?}"
BASE_WALL_MS="${B[wall_ms_per_frame]:-?}"
BASE_EMU_MS="${B[emu_ms_per_frame]:-?}"
BASE_PRESENT_MS="${B[present_ms_per_frame]:-?}"
BASE_WALL_P50="$(ns_to_ms "${B[wall_p50_ns]:-0}")"
BASE_WALL_P99="$(ns_to_ms "${B[wall_p99_ns]:-0}")"
BASE_EMU_P50="$(ns_to_ms "${B[emu_p50_ns]:-0}")"
BASE_EMU_P99="$(ns_to_ms "${B[emu_p99_ns]:-0}")"
BASE_PRESENT_P50="$(ns_to_ms "${B[present_p50_ns]:-0}")"
BASE_PRESENT_P99="$(ns_to_ms "${B[present_p99_ns]:-0}")"
BASE_FPS="$(fps_from_wall_ms "$BASE_WALL_MS")"
BASE_CADENCE="${B[target_cadence_pct]:-?}"
BASE_ON_TARGET="${B[on_target_frames]:-?}"
BASE_AUDIO="${B[audio_samples]:-?}"
BASE_RSS_KB="$(read_rss_kb "$BASE_TIME" || true)"
BASE_RSS_MB="-"
if [[ -n "$BASE_RSS_KB" ]]; then BASE_RSS_MB="$(kb_to_mb "$BASE_RSS_KB")"; fi

declare -a R_BACKEND=() R_FRAMES=() R_WALL=() R_WALL_P50=() R_WALL_P99=() \
  R_EMU=() R_EMU_P50=() R_EMU_P99=() R_PRESENT=() R_PRESENT_P50=() R_PRESENT_P99=() \
  R_FPS=() R_CADENCE=() R_ON_TARGET=() R_AUDIO=() R_HASH=() R_MATCH=() R_RSS_MB=() R_RSS_KB=()

for ((i = 1; i <= RUNS; i++)); do
  out_file="$TMP_DIR/run-${i}.out"
  time_file="$TMP_DIR/run-${i}.time"
  rc=0
  run_ui "$MODE" "$out_file" "$time_file" || rc=$?
  if [[ "$rc" -ne 0 ]]; then
    FAIL_REASONS+=("run $i: command failed (rc=$rc)")
    R_BACKEND+=("-"); R_FRAMES+=("$FRAMES"); R_WALL+=("-"); R_WALL_P50+=("-"); R_WALL_P99+=("-")
    R_EMU+=("-"); R_EMU_P50+=("-"); R_EMU_P99+=("-"); R_PRESENT+=("-"); R_PRESENT_P50+=("-"); R_PRESENT_P99+=("-")
    R_FPS+=("-"); R_CADENCE+=("-"); R_ON_TARGET+=("-"); R_AUDIO+=("-")
    R_HASH+=("-"); R_MATCH+=("FAIL"); R_RSS_MB+=("-"); R_RSS_KB+=("")
    continue
  fi
  if ! parse_bench "$out_file"; then
    FAIL_REASONS+=("run $i: no complete DESKTOP_UI_BENCH line")
    R_BACKEND+=("-"); R_FRAMES+=("$FRAMES"); R_WALL+=("-"); R_WALL_P50+=("-"); R_WALL_P99+=("-")
    R_EMU+=("-"); R_EMU_P50+=("-"); R_EMU_P99+=("-"); R_PRESENT+=("-"); R_PRESENT_P50+=("-"); R_PRESENT_P99+=("-")
    R_FPS+=("-"); R_CADENCE+=("-"); R_ON_TARGET+=("-"); R_AUDIO+=("-")
    R_HASH+=("-"); R_MATCH+=("FAIL"); R_RSS_MB+=("-"); R_RSS_KB+=("")
    continue
  fi

  hash="$(printf '%s' "${B[fb_hash]}" | normalize_hash)"
  match="ok"
  if [[ "$hash" != "$BASE_HASH" ]]; then
    match="MISMATCH"
    FAIL_REASONS+=("run $i: fb_hash=0x${hash} != headless baseline 0x${BASE_HASH}")
  fi
  wall_ms="${B[wall_ms_per_frame]}"
  wall_p50="$(ns_to_ms "${B[wall_p50_ns]:-0}")"
  wall_p99="$(ns_to_ms "${B[wall_p99_ns]:-0}")"
  emu_ms="${B[emu_ms_per_frame]}"
  emu_p50="$(ns_to_ms "${B[emu_p50_ns]:-0}")"
  emu_p99="$(ns_to_ms "${B[emu_p99_ns]:-0}")"
  present_ms="${B[present_ms_per_frame]}"
  present_p50="$(ns_to_ms "${B[present_p50_ns]:-0}")"
  present_p99="$(ns_to_ms "${B[present_p99_ns]:-0}")"
  fps="$(fps_from_wall_ms "$wall_ms")"
  cadence="${B[target_cadence_pct]:-?}"
  on_target="${B[on_target_frames]:-?}"
  frames_seen="${B[frames]:-$FRAMES}"
  audio="${B[audio_samples]:-?}"
  rss_kb="$(read_rss_kb "$time_file" || true)"
  rss_mb="-"
  if [[ -n "$rss_kb" ]]; then rss_mb="$(kb_to_mb "$rss_kb")"; fi

  if [[ -n "$MAX_P99_MS" ]] && \
    awk -v ns="${B[wall_p99_ns]}" -v t="$MAX_P99_MS" 'BEGIN { exit !((ns + 0) > (t + 0) * 1000000.0) }'; then
    FAIL_REASONS+=("run $i: wall p99 ${wall_p99} ms > ${MAX_P99_MS} ms")
  fi
  if [[ -n "$MIN_CADENCE_PCT" ]] && \
    awk -v c="$cadence" -v m="$MIN_CADENCE_PCT" 'BEGIN { exit !((c + 0) < (m + 0)) }'; then
    FAIL_REASONS+=("run $i: target cadence ${cadence}% < ${MIN_CADENCE_PCT}% (unpaced bench cadence is synthetic)")
  fi

  R_BACKEND+=("${B[backend]:-?}"); R_FRAMES+=("$frames_seen"); R_WALL+=("$wall_ms")
  R_WALL_P50+=("$wall_p50"); R_WALL_P99+=("$wall_p99")
  R_EMU+=("$emu_ms"); R_EMU_P50+=("$emu_p50"); R_EMU_P99+=("$emu_p99")
  R_PRESENT+=("$present_ms"); R_PRESENT_P50+=("$present_p50"); R_PRESENT_P99+=("$present_p99")
  R_FPS+=("$fps"); R_CADENCE+=("$cadence"); R_ON_TARGET+=("$on_target")
  R_AUDIO+=("$audio"); R_HASH+=("$hash"); R_MATCH+=("$match")
  R_RSS_MB+=("$rss_mb"); R_RSS_KB+=("$rss_kb")
done

if [[ "$RUNS" -gt 1 ]]; then
  first_rss="${R_RSS_KB[0]}"
  last_rss="${R_RSS_KB[$((RUNS - 1))]}"
  if [[ "$first_rss" =~ ^[0-9]+$ && "$last_rss" =~ ^[0-9]+$ ]]; then
    growth_mb="$(LC_ALL=C awk -v a="$first_rss" -v b="$last_rss" 'BEGIN { printf "%.2f", (b - a) / 1024.0 }')"
    if awk -v g="$growth_mb" -v t="$RSS_GROWTH_WARN_MB" 'BEGIN { exit !((g + 0) > (t + 0)) }'; then
      WARN_REASONS+=("RSS grew ${growth_mb} MB from run 1 to run $RUNS (> ${RSS_GROWTH_WARN_MB} MB)")
    fi
  fi
fi

echo "==> F0a desktop UI soak"
echo "rom: $ROM_PATH"
echo "mode: $MODE | frames: $FRAMES | runs: $RUNS | timeout: ${TIMEOUT}s"
echo "Headless baseline: backend=${BASE_BACKEND} frames=${BASE_FRAMES} fb_hash=0x${BASE_HASH} wall=${BASE_WALL_MS} ms/f (p50/p99 ${BASE_WALL_P50}/${BASE_WALL_P99} ms) emu=${BASE_EMU_MS} ms/f (p50/p99 ${BASE_EMU_P50}/${BASE_EMU_P99} ms) present=${BASE_PRESENT_MS} ms/f (p50/p99 ${BASE_PRESENT_P50}/${BASE_PRESENT_P99} ms) FPS=${BASE_FPS} cadence=${BASE_CADENCE}% on-target=${BASE_ON_TARGET}/${BASE_FRAMES} audio_samples=${BASE_AUDIO} RSS=${BASE_RSS_MB} MB"
echo
echo "| run | backend | frames | wall ms/f | wall p50/p99 ms | emu ms/f | emu p50/p99 ms | present ms/f | present p50/p99 ms | FPS | cadence % | on-target | audio samples | fb_hash | vs headless | RSS MB |"
echo "|---:|---|---:|---:|---|---:|---|---:|---|---:|---:|---:|---:|---|---|---:|"
for ((i = 0; i < RUNS; i++)); do
  printf '| %d | %s | %s | %s | %s/%s | %s | %s/%s | %s | %s/%s | %s | %s | %s | %s | 0x%s | %s | %s |\n' \
    "$((i + 1))" "${R_BACKEND[$i]}" "${R_FRAMES[$i]}" "${R_WALL[$i]}" \
    "${R_WALL_P50[$i]}" "${R_WALL_P99[$i]}" "${R_EMU[$i]}" "${R_EMU_P50[$i]}" "${R_EMU_P99[$i]}" \
    "${R_PRESENT[$i]}" "${R_PRESENT_P50[$i]}" "${R_PRESENT_P99[$i]}" "${R_FPS[$i]}" \
    "${R_CADENCE[$i]}" "${R_ON_TARGET[$i]}/${R_FRAMES[$i]}" "${R_AUDIO[$i]}" \
    "${R_HASH[$i]}" "${R_MATCH[$i]}" "${R_RSS_MB[$i]}"
done
echo
if [[ "$RUNS" -gt 1 && -n "${R_RSS_KB[0]:-}" && -n "${R_RSS_KB[$((RUNS - 1))]:-}" && "${R_RSS_KB[0]}" =~ ^[0-9]+$ && "${R_RSS_KB[$((RUNS - 1))]}" =~ ^[0-9]+$ ]]; then
  echo "RSS growth run 1 -> run $RUNS: $(LC_ALL=C awk -v a="${R_RSS_KB[0]}" -v b="${R_RSS_KB[$((RUNS - 1))]}" 'BEGIN { printf "%+.2f", (b - a) / 1024.0 }') MB (warn > ${RSS_GROWTH_WARN_MB} MB)"
fi
echo "Note: --bench-frames does not sleep frame pacing in desktop_ui; wall/FPS are unpaced throughput (~mean wall_ms_per_frame) and target_cadence_pct is measured against the 16.67 ms interval without pacing (synthetic, not interactive cadence)."
if [[ ${#WARN_REASONS[@]} -gt 0 ]]; then
  for reason in "${WARN_REASONS[@]}"; do echo "WARN: $reason"; done
fi
if [[ ${#FAIL_REASONS[@]} -gt 0 ]]; then
  for reason in "${FAIL_REASONS[@]}"; do echo "FAIL: $reason"; done
fi

STATUS="PASS"
if [[ ${#FAIL_REASONS[@]} -gt 0 ]]; then
  STATUS="FAIL"
elif [[ ${#WARN_REASONS[@]} -gt 0 ]]; then
  STATUS="WARN"
fi
echo "RESULT: $STATUS"
if [[ "$STATUS" == "FAIL" ]]; then
  exit 1
fi
exit 0
