#!/usr/bin/env bash
# Headless verification of the Blood desktop UI (dust_desktop_ui).
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

FRAMES=30
ROM_PATH=""
SKIP_BUILD=0
SKIP_CONSOLES=0

usage() {
  cat <<'EOF'
usage: tools/verify_desktop_ui.sh [--rom <path>] [--frames N] [--skip-build] [--skip-consoles]

  --rom <path>    Verify one real ROM instead of the 5 homebrew ROMs.
  --frames N      Frames per ROM (default: 30; known hashes are for 30 frames).
  --skip-build    Skip dust_desktop_ui compile.
  --skip-consoles Skip 3DS/Switch homebrew checks (default: run when ROMs exist).
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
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
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --skip-consoles)
      SKIP_CONSOLES=1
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

if [[ -n "$ROM_PATH" && "$ROM_PATH" != /* ]]; then
  if [[ -f "$CALLER_PWD/$ROM_PATH" ]]; then
    ROM_PATH="$CALLER_PWD/$ROM_PATH"
  elif [[ -f "$ROOT/$ROM_PATH" ]]; then
    ROM_PATH="$ROOT/$ROM_PATH"
  fi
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
BENCH_BIN="${DUST_BLOOD_BENCH_BIN:-$ROOT/target/dust-blood-bench}"
ROMS_DIR="$ROOT/target/roms"
HOMEBREW_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)
HOMEBREW_HASHES=(
  d441745aa1af2325
  85b79a202ddf56aa
  9a024109e3df4494
  4bb1203367c3b2b8
  bc52c854787b4034
)
CONSOLE_NAMES=(3ds switch)
CONSOLE_ROMS=(homebrew_3ds.3dsx homebrew_nx.nro)
CONSOLE_FRAMES=(5 5)
CONSOLE_HASHES=(
  119d609d8730178c
  52bda05e66a4a325
)

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  if [[ -z "$BLOOD026" || ! -x "$BLOOD026" ]]; then
    echo "error: Blood compiler not found (set BLOOD_026_BIN or PATH)" >&2
    exit 1
  fi
  echo "==> Using $("$BLOOD026" --version 2>&1 | head -n 1)"

  manifest="$ROOT/packages/desktop_ui/package.blood"
  if [[ ! -f "$manifest" ]]; then
    while IFS= read -r candidate; do
      if grep -Eq '^[[:space:]]*name:[[:space:]]*"dust_desktop_ui"' "$candidate"; then
        manifest="$candidate"
        break
      fi
    done < <(find "$ROOT/packages" -maxdepth 2 -name package.blood -print 2>/dev/null)
  fi
  if [[ ! -f "$manifest" ]] || ! grep -Eq '^[[:space:]]*name:[[:space:]]*"dust_desktop_ui"' "$manifest"; then
    echo "error: dust_desktop_ui package not found under packages/" >&2
    exit 1
  fi

  echo "==> Building dust_desktop_ui"
  mkdir -p "$ROOT/target"
  "$BLOOD026" build dust_desktop_ui.main --release --opt 3 --lto full -o "$BIN"
fi

if [[ ! -x "$BIN" ]]; then
  echo "error: dust_desktop_ui binary missing or not executable: $BIN" >&2
  echo "hint: build dust_desktop_ui (without --skip-build) first" >&2
  exit 1
fi

# Detect flag spelling from --help so the verifier works with either CLI convention.
HELP_TEXT=""
if command -v timeout >/dev/null 2>&1; then
  HELP_TEXT="$(timeout 5 "$BIN" --help 2>&1 || true)"
else
  HELP_TEXT="$("$BIN" --help 2>&1 || true)"
fi

FRAME_FLAGS=()
if grep -q -- '--bench-frames' <<<"$HELP_TEXT"; then
  FRAME_FLAGS+=(--bench-frames)
fi
if grep -q -- '--frames' <<<"$HELP_TEXT"; then
  FRAME_FLAGS+=(--frames)
fi
if [[ ${#FRAME_FLAGS[@]} -eq 0 ]]; then
  FRAME_FLAGS=(--frames --bench-frames)
fi

HEADLESS_FLAG=""
if grep -Eq -- '(^|[[:space:],])--headless([[:space:],]|$)' <<<"$HELP_TEXT"; then
  HEADLESS_FLAG="--headless"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/verify-desktop-ui.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

normalize_hash() {
  tr 'A-F' 'a-f' | sed -E 's/^0x//'
}

extract_fb_hash() {
  grep -oE 'fb_hash=0x?[0-9a-fA-F]+' | tail -n 1 | sed -E 's/^fb_hash=//' | normalize_hash
}

run_ui() {
  local rom="$1"
  local out_file="$TMP_DIR/ui.out"
  local frame_flag headless_args
  for frame_flag in "${FRAME_FLAGS[@]}"; do
    for headless_args in "headless" "plain"; do
      local args=(--rom "$rom" "$frame_flag" "$FRAMES")
      if [[ "$headless_args" == "headless" ]]; then
        if [[ -n "$HEADLESS_FLAG" ]]; then
          args=("$HEADLESS_FLAG" "${args[@]}")
        else
          # Try an explicit headless flag if --help did not advertise one.
          args=(--headless "${args[@]}")
        fi
      fi
      local rc=0
      set +e
      if command -v timeout >/dev/null 2>&1; then
        SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy SDL_AUDIO_DRIVER=dummy \
          timeout "${VERIFY_DESKTOP_UI_TIMEOUT:-180}" "$BIN" "${args[@]}" >"$out_file" 2>&1
        rc=$?
      else
        SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy SDL_AUDIO_DRIVER=dummy \
          "$BIN" "${args[@]}" >"$out_file" 2>&1
        rc=$?
      fi
      set -e
      local hash=""
      if [[ "$rc" -eq 0 ]]; then
        hash="$(extract_fb_hash <"$out_file" || true)"
      fi
      if [[ -n "$hash" ]]; then
        printf '%s\n' "$hash"
        return 0
      fi
      # If the first flag combination is rejected, try the next one.
      if [[ "$rc" -eq 0 && -z "$hash" ]]; then
        break
      fi
    done
  done
  echo "error: dust_desktop_ui did not emit fb_hash for $rom (last output):" >&2
  tail -n 20 "$out_file" >&2 || true
  return 1
}

run_console_ui() {
  local console="$1"
  local rom="$2"
  local frames="$3"
  local out_file="$TMP_DIR/console-$console.out"
  local rc=0
  set +e
  if command -v timeout >/dev/null 2>&1; then
    SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy SDL_AUDIO_DRIVER=dummy \
      timeout "${VERIFY_DESKTOP_UI_TIMEOUT:-180}" "$BIN" \
      --console "$console" --rom "$rom" --headless-frames "$frames" >"$out_file" 2>&1
    rc=$?
  else
    SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy SDL_AUDIO_DRIVER=dummy \
      "$BIN" --console "$console" --rom "$rom" --headless-frames "$frames" >"$out_file" 2>&1
    rc=$?
  fi
  set -e
  if [[ "$rc" -ne 0 ]]; then
    echo "error: dust_desktop_ui failed for $console $rom (rc=$rc):" >&2
    tail -n 20 "$out_file" >&2 || true
    return 1
  fi
  if ! grep -q 'backend=blood_ui_headless' "$out_file"; then
    echo "error: dust_desktop_ui did not report backend=blood_ui_headless for $console $rom:" >&2
    tail -n 20 "$out_file" >&2 || true
    return 1
  fi
  local hash=""
  hash="$(extract_fb_hash <"$out_file" || true)"
  if [[ -z "$hash" ]]; then
    echo "error: dust_desktop_ui did not emit fb_hash for $console $rom:" >&2
    tail -n 20 "$out_file" >&2 || true
    return 1
  fi
  printf '%s\n' "$hash"
}

oracle_fb_hash() {
  local rom="$1"
  if [[ ! -x "$BENCH_BIN" && "$SKIP_BUILD" -eq 0 && -x "$BLOOD026" ]]; then
    echo "==> Building dust_blood_bench oracle" >&2
    mkdir -p "$ROOT/target"
    if ! "$BLOOD026" build dust_bench_cli.main --release --opt 3 --lto full -o "$BENCH_BIN" >&2; then
      echo "error: failed to build dust_blood_bench oracle at $BENCH_BIN" >&2
      return 1
    fi
  fi
  if [[ ! -x "$BENCH_BIN" ]]; then
    echo "error: dust_blood_bench oracle binary missing: $BENCH_BIN" >&2
    echo "hint: build dust_bench_cli.main or drop --skip-build" >&2
    return 1
  fi
  local out rc=0 hash=""
  set +e
  out="$("$BENCH_BIN" --rom "$rom" --frames "$FRAMES" 2>&1)"
  rc=$?
  set -e
  if [[ "$rc" -ne 0 ]]; then
    echo "error: dust_blood_bench failed (rc=$rc) for $rom:" >&2
    printf '%s\n' "$out" | tail -n 10 >&2
    return 1
  fi
  hash="$(printf '%s\n' "$out" | extract_fb_hash || true)"
  if [[ -z "$hash" ]]; then
    echo "error: dust_blood_bench emitted no fb_hash for $rom" >&2
    printf '%s\n' "$out" | tail -n 10 >&2
    return 1
  fi
  printf '%s\n' "$hash"
}

FAILURES=0
TOTAL=0

verify_one() {
  local rom="$1"
  local expected="$2"
  local label="$3"
  TOTAL=$((TOTAL + 1))
  local actual=""
  if ! actual="$(run_ui "$rom")"; then
    printf 'FAIL  %-28s (no fb_hash)\n' "$label"
    FAILURES=$((FAILURES + 1))
    return
  fi
  if [[ "$actual" == "$expected" ]]; then
    printf 'PASS  %-28s fb_hash=%s\n' "$label" "$actual"
  else
    printf 'FAIL  %-28s fb_hash=%s expected=%s\n' "$label" "$actual" "$expected"
    FAILURES=$((FAILURES + 1))
  fi
}

verify_console_one() {
  local console="$1"
  local rom="$2"
  local frames="$3"
  local expected="$4"
  local label="$5"
  TOTAL=$((TOTAL + 1))
  local actual=""
  if ! actual="$(run_console_ui "$console" "$rom" "$frames")"; then
    printf 'FAIL  %-28s (%s, no fb_hash/backend)\n' "$label" "$console"
    FAILURES=$((FAILURES + 1))
    return
  fi
  if [[ "$actual" == "$expected" ]]; then
    printf 'PASS  %-28s fb_hash=%s backend=blood_ui_headless (%s, %sf)\n' \
      "$label" "$actual" "$console" "$frames"
  else
    printf 'FAIL  %-28s fb_hash=%s expected=%s (%s, %sf)\n' \
      "$label" "$actual" "$expected" "$console" "$frames"
    FAILURES=$((FAILURES + 1))
  fi
}

echo "==> frames: $FRAMES"

if [[ -n "$ROM_PATH" ]]; then
  if [[ ! -f "$ROM_PATH" ]]; then
    echo "error: ROM not found: $ROM_PATH" >&2
    exit 1
  fi
  if ! expected="$(oracle_fb_hash "$ROM_PATH")"; then
    echo "FAIL  $(basename "$ROM_PATH")"
    exit 1
  fi
  verify_one "$ROM_PATH" "$expected" "$(basename "$ROM_PATH")"
else
  missing=0
  for rom in "${HOMEBREW_ROMS[@]}"; do
    [[ -f "$ROMS_DIR/$rom" ]] || missing=1
  done
  if [[ "$SKIP_CONSOLES" -eq 0 ]]; then
    for rom in "${CONSOLE_ROMS[@]}"; do
      [[ -f "$ROMS_DIR/$rom" ]] || missing=1
    done
  fi
  if [[ "$missing" -eq 1 ]]; then
    echo "==> Generating homebrew ROMs"
    python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR" >/dev/null
  fi

  for i in "${!HOMEBREW_ROMS[@]}"; do
    rom="${HOMEBREW_ROMS[$i]}"
    rom_path="$ROMS_DIR/$rom"
    if [[ ! -f "$rom_path" ]]; then
      printf 'FAIL  %-28s (missing ROM)\n' "$rom"
      FAILURES=$((FAILURES + 1))
      TOTAL=$((TOTAL + 1))
      continue
    fi
    if [[ "$FRAMES" -eq 30 ]]; then
      expected="${HOMEBREW_HASHES[$i]}"
    else
      if ! expected="$(oracle_fb_hash "$rom_path")"; then
        printf 'FAIL  %-28s (oracle unavailable)\n' "$rom"
        FAILURES=$((FAILURES + 1))
        TOTAL=$((TOTAL + 1))
        continue
      fi
    fi
    verify_one "$rom_path" "$expected" "$rom"
  done

  if [[ "$SKIP_CONSOLES" -eq 0 ]]; then
    echo "==> console checks (3DS/Switch, 5 frames)"
    for i in "${!CONSOLE_ROMS[@]}"; do
      console="${CONSOLE_NAMES[$i]}"
      rom="${CONSOLE_ROMS[$i]}"
      rom_path="$ROMS_DIR/$rom"
      frames="${CONSOLE_FRAMES[$i]}"
      if [[ ! -f "$rom_path" ]]; then
        printf 'FAIL  %-28s (missing ROM)\n' "$rom"
        FAILURES=$((FAILURES + 1))
        TOTAL=$((TOTAL + 1))
        continue
      fi
      verify_console_one "$console" "$rom_path" "$frames" "${CONSOLE_HASHES[$i]}" "$rom"
    done
  fi
fi

echo
if [[ "$FAILURES" -eq 0 ]]; then
  echo "RESULT: PASS ($TOTAL/$TOTAL)"
  exit 0
fi
echo "RESULT: FAIL ($FAILURES/$TOTAL failed)"
exit 1
