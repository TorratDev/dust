#!/usr/bin/env bash
# F4 web verification: build dust_wasm, WASM E2E, static shell checks, dev server tests,
# real-browser CDP E2E (skipped when no Chromium browser is installed unless DUST_REQUIRE_BROWSER=1).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_BUILD=0

usage() {
  cat <<'EOF'
usage: tools/verify_web.sh [--skip-build]

  --skip-build   Skip the dust_wasm build and reuse an existing wasm.
                 Respects DUST_WASM (default target/dust_blood.wasm) and
                 DUST_ROMS_DIR (default target/roms).
  Without --skip-build, builds target/dust_blood.wasm and uses target/roms;
  homebrew ROMs are generated only if any of the five is missing.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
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

if [[ "$SKIP_BUILD" -eq 1 ]]; then
  WASM_PATH="${DUST_WASM:-target/dust_blood.wasm}"
  ROMS_DIR="${DUST_ROMS_DIR:-$ROOT/target/roms}"
else
  WASM_PATH="target/dust_blood.wasm"
  ROMS_DIR="$ROOT/target/roms"
fi

section() { printf '\n===== %s =====\n' "$1"; }

# Prefer the verified Blood 0.0.26 toolchain when present; otherwise use blood from PATH.
BLOOD_BIN="${BLOOD_026_BIN:-}"
if [[ -z "$BLOOD_BIN" ]]; then
  if [[ -x /tmp/opencode/bloodtc/.toolchain/0.0.26/blood ]]; then
    BLOOD_BIN=/tmp/opencode/bloodtc/.toolchain/0.0.26/blood
    export BLOOD_STD_STORE="${BLOOD_STD_STORE:-/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store}"
  elif command -v blood >/dev/null 2>&1; then
    BLOOD_BIN="$(command -v blood)"
  elif [[ -x "$HOME/.blood/bin/blood" ]]; then
    BLOOD_BIN="$HOME/.blood/bin/blood"
  fi
fi
if [[ -n "${BLOOD_STD_STORE:-}" ]]; then
  export BLOOD_STD_STORE
fi
export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"

# Local Clang/wasm-ld/sysroot when present (same host setup as verify_desktop_ui.sh).
if [[ -z "${BLOOD_CC:-}" && -x /tmp/opencode/llvm/bin/wgpu-clang ]]; then
  export BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
fi
if [[ -x /tmp/opencode/llvm/bin/wasm-ld ]]; then
  case ":$PATH:" in
    *":/tmp/opencode/llvm/bin:"*) ;;
    *) export PATH="/tmp/opencode/llvm/bin:$PATH" ;;
  esac
fi

FAILURES=0
record() {
  local name="$1" status="$2"
  printf '%-6s %s\n' "$status" "$name"
  [[ "$status" == "FAIL" ]] && FAILURES=$((FAILURES + 1))
  return 0
}

run_stage() {
  local name="$1"
  shift
  section "$name"
  if "$@"; then
    record "$name" OK
  else
    record "$name" FAIL
  fi
}

run_browser_stage() {
  local name="Web browser CDP E2E"
  section "$name"
  local output status
  set +e
  output="$(env \
    DUST_WASM="$WASM_PATH" \
    DUST_ROM="$ROMS_DIR/homebrew_ds.nds" \
    node packages/wasm/web/tests/test_browser.mjs 2>&1)"
  status=$?
  set -e
  if [[ -n "$output" ]]; then printf '%s\n' "$output"; fi
  if [[ "$status" -ne 0 ]]; then
    record "$name" FAIL
  elif grep -q '^SKIP:' <<<"$output"; then
    record "$name" SKIP
  else
    record "$name" OK
  fi
}

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  section "Build dust_wasm"
  if [[ -z "$BLOOD_BIN" || ! -x "$BLOOD_BIN" ]]; then
    echo "error: Blood compiler not found (set BLOOD_026_BIN or PATH)" >&2
    record "build dust_wasm" FAIL
  else
    echo "==> Using $("$BLOOD_BIN" --version 2>&1 | head -n 1)"
    mkdir -p "$ROOT/target"
    if "$BLOOD_BIN" build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o "$WASM_PATH"; then
      record "build dust_wasm" OK
    else
      record "build dust_wasm" FAIL
    fi
  fi
else
  section "Build dust_wasm"
  echo "==> skipping build (--skip-build)"
  record "build dust_wasm" SKIP
fi

section "WASM artifact check"
if [[ ! -f "$WASM_PATH" ]]; then
  echo "error: wasm missing: $WASM_PATH (drop --skip-build or build dust_wasm first)" >&2
  record "wasm artifact" FAIL
elif [[ "$(head -c 4 "$WASM_PATH" | od -An -tx1 | tr -d ' \n')" != "0061736d" ]]; then
  echo "error: invalid wasm header: $WASM_PATH" >&2
  record "wasm artifact" FAIL
else
  echo "==> $(wc -c <"$WASM_PATH" | tr -d ' ') bytes, valid wasm header"
  record "wasm artifact" OK
fi

if [[ "$FAILURES" -gt 0 ]]; then
  echo
  echo "RESULT: FAIL"
  exit 1
fi

# run_e2e_wasm_rom.mjs needs the five homebrew DS ROMs.
REQUIRED_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)
missing_rom=0
for rom in "${REQUIRED_ROMS[@]}"; do
  [[ -f "$ROMS_DIR/$rom" ]] || missing_rom=1
done
if [[ "$missing_rom" -eq 1 ]]; then
  run_stage "Generate homebrew ROMs" python3 tools/gen_homebrew_roms.py "$ROMS_DIR"
  if [[ "$FAILURES" -gt 0 ]]; then
    echo
    echo "RESULT: FAIL"
    exit 1
  fi
fi

run_stage "E2E WASM core" node packages/wasm/run_e2e_wasm.mjs "$WASM_PATH"
run_stage "E2E WASM ROMs + web shell" env \
  DUST_ROMS_DIR="$ROMS_DIR" \
  node packages/wasm/run_e2e_wasm_rom.mjs "$WASM_PATH"
run_stage "Web static checks" python3 packages/wasm/web/check_static.py
run_stage "Web dev server tests" python3 packages/wasm/web/tests/test_server.py
run_browser_stage

section "Summary"
if [[ "$FAILURES" -eq 0 ]]; then
  record "F4 web verification" OK
  echo
  echo "RESULT: PASS"
  exit 0
fi
echo "==> $FAILURES stage(s) failed"
echo
echo "RESULT: FAIL"
exit 1
