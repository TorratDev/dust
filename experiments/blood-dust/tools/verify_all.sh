#!/usr/bin/env bash
# Full verification: Blood check + tests, native Blood/Rust ROM parity, WASM E2E.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

FRAMES=30
FRAMES_EXPLICIT=0
SKIP_WASM=0
SKIP_ORACLE=0
QUICK=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --frames)
      [[ $# -ge 2 ]] || { echo "error: missing value for --frames" >&2; exit 1; }
      FRAMES="$2"
      FRAMES_EXPLICIT=1
      shift 2
      ;;
    --frames=*)
      FRAMES="${1#--frames=}"
      FRAMES_EXPLICIT=1
      shift
      ;;
    --skip-wasm)
      SKIP_WASM=1
      shift
      ;;
    --skip-oracle)
      SKIP_ORACLE=1
      shift
      ;;
    --quick)
      QUICK=1
      shift
      ;;
    -h|--help)
      echo "usage: tools/verify_all.sh [--skip-wasm] [--skip-oracle] [--frames N] [--quick]"
      echo
      echo "  --frames N     Frames per ROM parity run (default: 30)."
      echo "  --skip-wasm    Skip the WASM build and Node E2E checks."
      echo "  --skip-oracle  Skip the frozen golden oracle (Blood vs golden_oracle.json)."
      echo "  --quick        Fast pass: 5 frames (unless --frames given) and skip WASM."
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if ! [[ "$FRAMES" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --frames must be a positive integer (got '$FRAMES')" >&2
  exit 1
fi

if [[ "$QUICK" -eq 1 ]]; then
  SKIP_WASM=1
  if [[ "$FRAMES_EXPLICIT" -eq 0 ]]; then
    FRAMES=5
  fi
fi

if ! command -v blood >/dev/null 2>&1 && [[ -x "$HOME/.blood/bin/blood" ]]; then
  export PATH="$HOME/.blood/bin:$PATH"
fi
if ! command -v blood >/dev/null 2>&1; then
  echo "error: blood not found in PATH or ~/.blood/bin" >&2
  exit 1
fi

# workspace.blood pins 0.0.26; newer toolchains require opting into the local pin.
if [[ -z "${BLOOD_TOOLCHAIN:-}" ]]; then
  BLOOD_VERSION="$(blood --version 2>&1 | head -n 1)"
  if [[ "$BLOOD_VERSION" != *"0.0.26"* ]]; then
    export BLOOD_TOOLCHAIN=local
  fi
fi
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

BLOOD_BIN="$ROOT/target/dust-blood-bench"
RUST_BIN="$ROOT/rust-bench/target/release/dust-rust-bench"
WASM_BIN="$ROOT/target/dust_blood.wasm"
ROMS_DIR="$ROOT/target/roms"
REQUIRED_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

STAGE_NAMES=()
STAGE_STATUS=()
FAILURES=0

record() {
  STAGE_NAMES+=("$1")
  STAGE_STATUS+=("$2")
  [[ "$2" == "FAIL" ]] && FAILURES=$((FAILURES + 1))
  return 0
}

run_stage() {
  local name="$1"
  shift
  echo "==> $name"
  if "$@"; then
    record "$name" OK
    return 0
  else
    record "$name" FAIL
    return 1
  fi
}

echo "## Toolchain"
echo "- blood: $(blood --version 2>&1 | head -n 1)"
echo "- BLOOD_TOOLCHAIN: ${BLOOD_TOOLCHAIN:-default}"
echo "- frames: $FRAMES"
echo

# 1-2. Blood typecheck and unit tests (always attempt both).
run_stage "blood check --all-errors" blood check --all-errors || true
run_stage "blood test" blood test || true

# 3. Homebrew ROMs.
mkdir -p "$ROMS_DIR"
missing_roms=0
for rom in "${REQUIRED_ROMS[@]}"; do
  [[ -f "$ROMS_DIR/$rom" ]] || missing_roms=1
done
if [[ "$missing_roms" -eq 1 ]]; then
  run_stage "generate homebrew ROMs" python3 tools/gen_homebrew_roms.py "$ROMS_DIR" || true
else
  echo "==> homebrew ROMs already present in target/roms"
  record "generate homebrew ROMs" OK
fi

# 4-5. Native benchmarks.
BLOOD_BUILT=0
RUST_BUILT=0
mkdir -p target
if run_stage "build Blood bench" blood build dust_bench_cli.main --release -o "$BLOOD_BIN"; then
  BLOOD_BUILT=1
fi
if [[ -x "$RUST_BIN" ]]; then
  echo "==> Rust bench already built: $RUST_BIN"
  record "build Rust bench" OK
  RUST_BUILT=1
elif run_stage "build Rust bench" cargo build --release --manifest-path rust-bench/Cargo.toml; then
  RUST_BUILT=1
fi

# 6. ROM parity.
if [[ "$BLOOD_BUILT" -eq 1 && "$RUST_BUILT" -eq 1 ]]; then
  for rom in "${REQUIRED_ROMS[@]}"; do
    rom_path="$ROMS_DIR/$rom"
    echo "==> parity: $rom (frames=$FRAMES)"
    if [[ ! -f "$rom_path" ]]; then
      echo "error: ROM not found: $rom_path" >&2
      record "parity $rom" FAIL
      continue
    fi
    out_file="$TMP_DIR/$rom.compare.txt"
    if python3 tools/compare_roms.py --require-all --frames "$FRAMES" "$rom_path" >"$out_file" 2>&1; then
      printf '    %-28s MATCH\n' "$rom"
      record "parity $rom" OK
    else
      printf '    %-28s DIFF\n' "$rom"
      cat "$out_file"
      record "parity $rom" FAIL
    fi
  done
else
  for rom in "${REQUIRED_ROMS[@]}"; do
    printf '    %-28s DIFF (bench binary unavailable)\n' "$rom"
    record "parity $rom" FAIL
  done
fi

# 7. Frozen golden oracle (Blood vs Rust baseline, no Rust required).
if [[ "$SKIP_ORACLE" -eq 1 ]]; then
  echo "==> skipping oracle golden (--skip-oracle)"
  record "oracle golden" SKIP
elif [[ ! -f tools/verify_oracle.sh || ! -f tools/golden_oracle.json ]]; then
  echo "==> skipping oracle golden (tools/verify_oracle.sh or tools/golden_oracle.json missing)"
  record "oracle golden" SKIP
elif [[ "$FRAMES" -ne 30 ]]; then
  echo "==> skipping oracle golden (golden baseline frozen at 30 frames; requested $FRAMES)"
  record "oracle golden" SKIP
elif [[ "$BLOOD_BUILT" -ne 1 || ! -x "$BLOOD_BIN" ]]; then
  echo "==> oracle golden (Blood bench binary unavailable)"
  record "oracle golden" FAIL
else
  ORACLE_BLOOD="${BLOOD_026_BIN:-}"
  if [[ -z "$ORACLE_BLOOD" ]]; then
    if [[ -x /tmp/opencode/bloodtc/.toolchain/0.0.26/blood ]]; then
      ORACLE_BLOOD=/tmp/opencode/bloodtc/.toolchain/0.0.26/blood
    else
      ORACLE_BLOOD="$(command -v blood)"
    fi
  fi
  if [[ -z "${BLOOD_STD_STORE:-}" && -d /tmp/opencode/bloodtc/.toolchain/0.0.26/std-store ]]; then
    BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store
  fi
  run_stage "oracle golden" env \
    BLOOD_026_BIN="$ORACLE_BLOOD" \
    BLOOD_STD_STORE="${BLOOD_STD_STORE:-}" \
    BLOOD_CC="${BLOOD_CC:-}" \
    PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-}" \
    DUST_BLOOD_BENCH_BIN="$BLOOD_BIN" \
    DUST_RUST_BENCH_BIN=/nonexistent/dust-rust-bench \
    tools/verify_oracle.sh --skip-build || true
fi

# 8. WASM build and E2E.
if [[ "$SKIP_WASM" -eq 1 ]]; then
  echo "==> skipping WASM (--skip-wasm/--quick)"
  record "WASM build + E2E" SKIP
else
  if run_stage "build dust_wasm" blood build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o "$WASM_BIN"; then
    cp "$WASM_BIN" packages/wasm/web/dust_blood.wasm
    run_stage "E2E WASM core" node packages/wasm/run_e2e_wasm.mjs "$WASM_BIN" || true
    run_stage "E2E WASM ROMs" node packages/wasm/run_e2e_wasm_rom.mjs "$WASM_BIN" || true
  else
    record "WASM copy to web" FAIL
    record "E2E WASM core" FAIL
    record "E2E WASM ROMs" FAIL
  fi
fi

# Summary.
echo
echo "## Verification Summary"
FAILED=0
for i in "${!STAGE_NAMES[@]}"; do
  printf '%-6s %s\n' "${STAGE_STATUS[$i]}" "${STAGE_NAMES[$i]}"
  if [[ "${STAGE_STATUS[$i]}" == "FAIL" ]]; then
    FAILED=1
  fi
done
echo
if [[ "$FAILED" -eq 0 ]]; then
  echo "RESULT: OK"
  exit 0
else
  echo "RESULT: FAIL ($FAILURES stage(s) failed)"
  exit 1
fi
