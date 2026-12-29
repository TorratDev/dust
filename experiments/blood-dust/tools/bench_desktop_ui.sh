#!/usr/bin/env bash
# Benchmark harness for the official Blood UI desktop frontend (dust_desktop_ui).
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

HEADLESS=0
ROM_PATH=""
FRAMES=30
RUNS=1
SKIP_BUILD=0
OUTPUT="markdown"
EXTRA_ARGS=()

usage() {
  cat <<'EOF'
usage: tools/bench_desktop_ui.sh [options]

  --headless       Run without opening a UI window (blood_ui_headless).
  --rom <path>     Benchmark one ROM instead of the 5 homebrew DS ROMs.
  --frames N       Frames per run (default: 30; known hashes are for 30 frames).
  --runs R         Number of runs per ROM (default: 1; 3 for stable medians).
  --skip-build     Reuse target/dust-desktop-ui without compiling.
  --no-audio       Forward --no-audio to desktop_ui.
  --no-gamepad     Forward --no-gamepad to desktop_ui.
  --output FMT     markdown (default) or json.
  -h, --help       Show this help.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --headless)
      HEADLESS=1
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
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --no-audio|--no-gamepad)
      EXTRA_ARGS+=("$1")
      shift
      ;;
    --output)
      [[ $# -ge 2 ]] || { echo "error: missing value for --output" >&2; exit 1; }
      OUTPUT="$2"
      shift 2
      ;;
    --output=*)
      OUTPUT="${1#--output=}"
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

if ! [[ "$FRAMES" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --frames must be a positive integer (got '$FRAMES')" >&2
  exit 1
fi
if ! [[ "$RUNS" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --runs must be a positive integer (got '$RUNS')" >&2
  exit 1
fi
case "$OUTPUT" in
  markdown|json) ;;
  *)
    echo "error: --output must be 'markdown' or 'json' (got '$OUTPUT')" >&2
    exit 1
    ;;
esac

if [[ -n "$ROM_PATH" && "$ROM_PATH" != /* ]]; then
  if [[ -f "$CALLER_PWD/$ROM_PATH" ]]; then
    ROM_PATH="$CALLER_PWD/$ROM_PATH"
  elif [[ -f "$ROOT/$ROM_PATH" ]]; then
    ROM_PATH="$ROOT/$ROM_PATH"
  fi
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
ROMS_DIR="$ROOT/target/roms"
HOMEBREW_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)
declare -A EXPECTED_HASH=(
  [homebrew_ds.nds]=d441745aa1af2325
  [homebrew_ds_bg4.nds]=85b79a202ddf56aa
  [homebrew_ds_obj.nds]=9a024109e3df4494
  [homebrew_ds_affine.nds]=4bb1203367c3b2b8
  [homebrew_ds_3d.nds]=bc52c854787b4034
)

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

if [[ -n "$ROM_PATH" ]]; then
  if [[ ! -f "$ROM_PATH" ]]; then
    echo "error: ROM not found: $ROM_PATH" >&2
    exit 1
  fi
  ROMS=("$ROM_PATH")
else
  missing=0
  for rom in "${HOMEBREW_ROMS[@]}"; do
    [[ -f "$ROMS_DIR/$rom" ]] || missing=1
  done
  if [[ "$missing" -eq 1 ]]; then
    echo "==> Generating homebrew ROMs" >&2
    python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR" >/dev/null
  fi
  ROMS=()
  for rom in "${HOMEBREW_ROMS[@]}"; do
    ROMS+=("$ROMS_DIR/$rom")
  done
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/bench-desktop-ui.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

normalize_hash() {
  tr 'A-F' 'a-f' | sed -E 's/^0x//'
}

ns_to_ms() {
  LC_ALL=C awk -v ns="$1" 'BEGIN { printf "%.3f", ns / 1000000.0 }'
}

json_escape() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}

FAILURES=0
FIRST_JSON=1
if [[ "$OUTPUT" == "markdown" ]]; then
  echo "| ROM | backend | frames | run | emu ms/f | present ms/f | wall ms/f | emu p50/p99 ms | present p50/p99 ms | fb_hash | check |"
  echo "|---|---|---:|---:|---:|---:|---:|---|---|---|---|"
else
  echo "["
fi

emit_row() {
  printf '| %s | %s | %s | %s | %s | %s | %s | %s/%s | %s/%s | %s | %s |\n' \
    "$1" "$2" "$3" "$4" "$5" "$6" "$7" "$8" "$9" "${10}" "${11}" "${12}" "${13}"
}

emit_json() {
  # args: rom backend frames run emu present wall emu_p50 emu_p99 pres_p50 pres_p99 fb_hash expected check error
  local sep=","
  if [[ "$FIRST_JSON" -eq 1 ]]; then sep=""; FIRST_JSON=0; fi
  printf '%s\n  {"rom":"%s","backend":"%s","frames":%s,"run":%s,"emu_ms_per_frame":%s,"present_ms_per_frame":%s,"wall_ms_per_frame":%s,"emu_p50_ns":%s,"emu_p99_ns":%s,"present_p50_ns":%s,"present_p99_ns":%s,"fb_hash":"%s","expected_fb_hash":"%s","check":"%s","error":"%s"}' \
    "$sep" "$(json_escape "$1")" "$(json_escape "$2")" "$3" "$4" "$5" "$6" "$7" \
    "$8" "$9" "${10}" "${11}" "${12}" "${13}" "${14}" "$(json_escape "${15}")"
}

declare -A F=()
LAST_ERROR=""
LAST_LINE=""

run_bench() {
  local rom="$1"
  local out_file="$TMP_DIR/bench.out"
  local args=(--rom "$rom" --bench-frames "$FRAMES")
  if [[ "$HEADLESS" -eq 1 ]]; then
    args=(--headless "${args[@]}")
  fi
  if [[ ${#EXTRA_ARGS[@]} -gt 0 ]]; then
    args+=("${EXTRA_ARGS[@]}")
  fi
  local rc=0
  set +e
  if command -v timeout >/dev/null 2>&1; then
    timeout "${BENCH_DESKTOP_UI_TIMEOUT:-300}" "$BIN" "${args[@]}" >"$out_file" 2>&1
    rc=$?
  else
    "$BIN" "${args[@]}" >"$out_file" 2>&1
    rc=$?
  fi
  set -e
  if [[ "$rc" -ne 0 ]]; then
    LAST_ERROR="exit=$rc"
    return 1
  fi
  local line
  line="$(grep 'DESKTOP_UI_BENCH ' "$out_file" | tail -n 1 || true)"
  if [[ -z "$line" ]]; then
    LAST_ERROR="no DESKTOP_UI_BENCH line"
    return 1
  fi
  F=()
  local tok
  for tok in $line; do
    case "$tok" in
      *=*) F["${tok%%=*}"]="${tok#*=}" ;;
    esac
  done
  if [[ -z "${F[fb_hash]:-}" || -z "${F[emu_ms_per_frame]:-}" ]]; then
    LAST_ERROR="incomplete DESKTOP_UI_BENCH fields"
    return 1
  fi
  LAST_LINE="$line"
  return 0
}

for rom in "${ROMS[@]}"; do
  base="$(basename "$rom")"
  expected=""
  if [[ "$FRAMES" -eq 30 && -n "${EXPECTED_HASH[$base]:-}" ]]; then
    expected="${EXPECTED_HASH[$base]}"
  fi
  for ((run = 1; run <= RUNS; run++)); do
    LAST_ERROR=""
    LAST_LINE=""
    if run_bench "$rom"; then
      hash="$(printf '%s' "${F[fb_hash]}" | normalize_hash)"
      check="skipped"
      if [[ -n "$expected" ]]; then
        if [[ "$hash" == "$expected" ]]; then
          check="ok"
        else
          check="fail"
          LAST_ERROR="fb_hash mismatch (expected $expected)"
          FAILURES=$((FAILURES + 1))
        fi
      fi
      if [[ "$OUTPUT" == "markdown" ]]; then
        emit_row "$base" "${F[backend]}" "${F[frames]}" "$run" \
          "${F[emu_ms_per_frame]}" "${F[present_ms_per_frame]}" "${F[wall_ms_per_frame]}" \
          "$(ns_to_ms "${F[emu_p50_ns]}")" "$(ns_to_ms "${F[emu_p99_ns]}")" \
          "$(ns_to_ms "${F[present_p50_ns]}")" "$(ns_to_ms "${F[present_p99_ns]}")" \
          "0x$hash" "$check"
      else
        emit_json "$base" "${F[backend]}" "${F[frames]}" "$run" \
          "${F[emu_ms_per_frame]}" "${F[present_ms_per_frame]}" "${F[wall_ms_per_frame]}" \
          "${F[emu_p50_ns]}" "${F[emu_p99_ns]}" "${F[present_p50_ns]}" "${F[present_p99_ns]}" \
          "0x$hash" "${expected:+0x$expected}" "$check" "$LAST_ERROR"
      fi
    else
      FAILURES=$((FAILURES + 1))
      if [[ "$OUTPUT" == "markdown" ]]; then
        emit_row "$base" "-" "$FRAMES" "$run" "-" "-" "-" "-" "-" "-" "-" "FAIL ($LAST_ERROR)"
      else
        emit_json "$base" "-" "$FRAMES" "$run" "null" "null" "null" "null" "null" "null" "null" \
          "" "" "fail" "$LAST_ERROR"
      fi
    fi
  done
done

if [[ "$OUTPUT" == "json" ]]; then
  echo
  echo "]"
fi

if [[ "$FAILURES" -gt 0 ]]; then
  echo "error: $FAILURES benchmark run(s) failed" >&2
  exit 1
fi
