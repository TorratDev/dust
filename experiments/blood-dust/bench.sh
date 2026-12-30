#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

RUNS=5
RUNS_EXPLICIT=0
HOMEBREW_FRAMES=30
SUITE="all"
SKIP_WASM=0
ROM=""
ROM_FRAMES=30
ROM_ONLY=0
ROM_HOMEBREW=0
WITH_RUST=0
if [[ "${BENCH_WITH_RUST:-0}" == "1" ]]; then
  WITH_RUST=1
fi

while [[ $# -gt 0 ]]; do
  case "$1" in
    --with-rust)
      WITH_RUST=1
      shift
      ;;
    --rom)
      [[ $# -ge 2 ]] || { echo "error: missing value for --rom" >&2; exit 1; }
      ROM="$2"
      shift 2
      ;;
    --rom=*)
      ROM="${1#--rom=}"
      shift
      ;;
    --rom-frames)
      [[ $# -ge 2 ]] || { echo "error: missing value for --rom-frames" >&2; exit 1; }
      ROM_FRAMES="$2"
      shift 2
      ;;
    --rom-frames=*)
      ROM_FRAMES="${1#--rom-frames=}"
      shift
      ;;
    --rom-only)
      ROM_ONLY=1
      shift
      ;;
    --rom-homebrew|--rom-all)
      ROM_HOMEBREW=1
      shift
      ;;
    --runs)
      [[ $# -ge 2 ]] || { echo "error: missing value for --runs" >&2; exit 1; }
      RUNS="$2"
      RUNS_EXPLICIT=1
      shift 2
      ;;
    --runs=*)
      RUNS="${1#--runs=}"
      RUNS_EXPLICIT=1
      shift
      ;;
    --suite)
      [[ $# -ge 2 ]] || { echo "error: missing value for --suite" >&2; exit 1; }
      SUITE="$2"
      shift 2
      ;;
    --suite=*)
      SUITE="${1#--suite=}"
      shift
      ;;
    --homebrew)
      SUITE="homebrew"
      shift
      ;;
    --skip-wasm)
      SKIP_WASM=1
      shift
      ;;
    -h|--help)
      echo "usage: ./bench.sh [--with-rust] [--runs N] [--suite all|ds|3ds|switch|e2e|homebrew] [--homebrew] [--skip-wasm]"
      echo "       ./bench.sh --with-rust --rom <rom.nds> [--rom-frames N] [--runs N] [--rom-only] [--skip-wasm]"
      echo "       ./bench.sh --with-rust --rom-homebrew [--rom-frames N] [--runs N]"
      echo
      echo "  --with-rust        Legacy opt-in: build/run Rust bench and Blood vs Rust comparisons"
      echo "                     (also BENCH_WITH_RUST=1). Without it this script exits; use"
      echo "                     tools/verify_oracle.sh or tools/bench_desktop_ui.sh for Blood-only checks."
      echo "  --rom <path>       Run interleaved Blood vs Rust on a DS ROM and verify ROM_RESULT hashes."
      echo "  --rom-frames <N>   Frames per ROM run (default: 30)."
      echo "  --rom-only         Run only the ROM comparison (skip the micro/e2e suite)."
      echo "  --rom-homebrew     Compare Blood vs Rust on the 5 DS homebrew ROMs (4 2D + 3D) and emit one combined report."
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if ! [[ "$RUNS" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --runs must be a positive integer (got '$RUNS')" >&2
  exit 1
fi

case "$SUITE" in
  all|ds|3ds|switch|e2e|homebrew) ;;
  *)
    echo "error: --suite must be all|ds|3ds|switch|e2e|homebrew (got '$SUITE')" >&2
    exit 1
    ;;
esac

if ! [[ "$ROM_FRAMES" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --rom-frames must be a positive integer (got '$ROM_FRAMES')" >&2
  exit 1
fi

if [[ "$ROM_ONLY" -eq 1 && -z "$ROM" && "$ROM_HOMEBREW" -eq 0 ]]; then
  echo "error: --rom-only requires --rom <path.nds>" >&2
  exit 1
fi

if [[ "$ROM_HOMEBREW" -eq 1 && -n "$ROM" ]]; then
  echo "error: --rom-homebrew cannot be combined with --rom" >&2
  exit 1
fi

if [[ "$WITH_RUST" -ne 1 ]]; then
  echo "error: bench.sh compares Blood vs Rust and builds Rust only with explicit opt-in." >&2
  echo "Use --with-rust or BENCH_WITH_RUST=1 for the legacy Blood vs Rust benchmark." >&2
  echo "Blood-only alternatives:" >&2
  echo "  tools/verify_oracle.sh            # frozen Rust oracle baseline (no Rust build)" >&2
  echo "  tools/bench_desktop_ui.sh --headless" >&2
  exit 2
fi

if [[ -n "$ROM" && ! -f "$ROM" ]]; then
  echo "error: ROM not found: $ROM" >&2
  exit 1
fi

if [[ "$SUITE" == "homebrew" && "$RUNS_EXPLICIT" -eq 0 ]]; then
  RUNS=1
fi

canonicalize_path() {
  local path="$1" out dir base physical target link cur count
  [[ -n "$path" ]] || return 1
  if out="$(readlink -f -- "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
    printf '%s\n' "$out"
    return 0
  fi
  if command -v realpath >/dev/null 2>&1; then
    if out="$(realpath -- "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
      printf '%s\n' "$out"
      return 0
    fi
  fi
  if command -v python3 >/dev/null 2>&1; then
    if out="$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
      printf '%s\n' "$out"
      return 0
    fi
  fi
  # Portable fallback: physical parent dirs plus symlink-chain resolution.
  case "$path" in
    /*) cur="$path" ;;
    *) cur="$PWD/$path" ;;
  esac
  while [[ "$cur" == */ && "$cur" != "/" ]]; do
    cur="${cur%/}"
  done
  [[ -n "$cur" ]] || cur="/"
  count=0
  while [[ "$count" -lt 40 ]]; do
    count=$((count + 1))
    if [[ "$cur" == "/" ]]; then
      printf '/\n'
      return 0
    fi
    dir="$(dirname -- "$cur")" || return 1
    base="$(basename -- "$cur")" || return 1
    if [[ "$base" == "." ]]; then
      cur="$dir"
      while [[ "$cur" == */ && "$cur" != "/" ]]; do
        cur="${cur%/}"
      done
      continue
    fi
    if ! physical="$(cd -P -- "$dir" 2>/dev/null && pwd -P)"; then
      return 1
    fi
    [[ -n "$physical" ]] || physical="/"
    if [[ "$base" == ".." ]]; then
      if [[ "$physical" == "/" ]]; then
        cur="/"
      else
        cur="$(dirname -- "$physical")" || return 1
      fi
      continue
    fi
    if [[ "$physical" == "/" ]]; then
      cur="/$base"
    else
      cur="$physical/$base"
    fi
    if [[ -L "$cur" ]]; then
      target=""
      if command -v readlink >/dev/null 2>&1; then
        target="$(readlink "$cur" 2>/dev/null)" || target=""
      fi
      if [[ -z "$target" ]]; then
        link="$(ls -ld "$cur" 2>/dev/null)" || link=""
        case "$link" in
          l*' -> '*) target="${link##* -> }" ;;
        esac
      fi
      [[ -n "$target" ]] || return 1
      case "$target" in
        /*) cur="$target" ;;
        *) cur="$physical/$target" ;;
      esac
      while [[ "$cur" == */ && "$cur" != "/" ]]; do
        cur="${cur%/}"
      done
      continue
    fi
    printf '%s\n' "$cur"
    return 0
  done
  return 1
}

LOCAL_BLOOD_026="/tmp/opencode/bloodtc/.toolchain/0.0.26/blood"
LOCAL_STD_STORE_026="/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store"
LOCAL_BLOOD_026_CANON="$(canonicalize_path "$LOCAL_BLOOD_026" 2>/dev/null || true)"
[[ -n "$LOCAL_BLOOD_026_CANON" ]] || LOCAL_BLOOD_026_CANON="$LOCAL_BLOOD_026"
LOCAL_STD_STORE_026_CANON="$(canonicalize_path "$LOCAL_STD_STORE_026" 2>/dev/null || true)"
[[ -n "$LOCAL_STD_STORE_026_CANON" ]] || LOCAL_STD_STORE_026_CANON="$LOCAL_STD_STORE_026"

BLOOD_026=""
FOUND_BLOOD_VERSIONS=()
for candidate in \
  "${BLOOD_026_BIN:-}" \
  "$(command -v blood 2>/dev/null || true)" \
  "$LOCAL_BLOOD_026" \
  "${HOME:-}/.blood/bin/blood"; do
  [[ -n "$candidate" && -x "$candidate" ]] || continue
  candidate="$(canonicalize_path "$candidate")" || continue
  [[ -n "$candidate" && -x "$candidate" ]] || continue
  version="$("$candidate" --version 2>&1 | head -n 1 || true)"
  if [[ "$version" =~ ^blood[[:space:]]+0\.0\.26([[:space:]]|$) ]]; then
    BLOOD_026="$candidate"
    break
  fi
  FOUND_BLOOD_VERSIONS+=("$candidate: ${version:-<no version output>}")
done
if [[ -z "$BLOOD_026" ]]; then
  if [[ ${#FOUND_BLOOD_VERSIONS[@]} -gt 0 ]]; then
    found_list="$(printf '%s; ' "${FOUND_BLOOD_VERSIONS[@]}")"
    found_list="${found_list%; }"
    echo "error: Blood 0.0.26 required (found $found_list); set BLOOD_026_BIN or install Blood 0.0.26" >&2
  else
    echo "error: Blood 0.0.26 not found (set BLOOD_026_BIN or add Blood 0.0.26 to PATH)" >&2
  fi
  exit 1
fi
if [[ "$BLOOD_026" == "$LOCAL_BLOOD_026_CANON" ]]; then
  export BLOOD_STD_STORE="${BLOOD_STD_STORE:-$LOCAL_STD_STORE_026_CANON}"
fi
export PATH="$(dirname "$BLOOD_026"):$PATH"
export BLOOD_026_BIN="$BLOOD_026"

now_s() {
  python3 -c 'import time; print(f"{time.perf_counter():.6f}")'
}

elapsed_s() {
  python3 - "$1" "$2" <<'PY'
import sys
print(f"{float(sys.argv[2]) - float(sys.argv[1]):.3f}")
PY
}

stripped_size() {
  local src="$1"
  local tmp
  tmp="$(mktemp)"
  cp "$src" "$tmp"
  strip "$tmp" 2>/dev/null || true
  wc -c < "$tmp" | tr -d ' '
  rm -f "$tmp"
}

echo "## Toolchain Versions"
echo "- blood: $("$BLOOD_026" --version 2>&1 | head -n 1)"
echo "- rustc: $(rustc --version 2>&1 | head -n 1)"
echo "- cargo: $(cargo --version 2>&1 | head -n 1)"
echo "- clang: $(clang --version 2>&1 | head -n 1 || echo unavailable)"
echo "- wasm-ld: $(wasm-ld --version 2>&1 | head -n 1 || echo unavailable)"
echo "- ld.lld: $(ld.lld --version 2>&1 | head -n 1 || echo unavailable)"
echo "- node: $(node --version 2>&1 | head -n 1 || echo unavailable)"
echo "- python3: $(python3 --version 2>&1 | head -n 1)"
echo "- uname: $(uname -a)"
echo

mkdir -p "$ROOT/target"

BLOOD_BIN="$ROOT/target/dust-blood-bench"
RUST_BIN="$ROOT/rust-bench/target/release/dust-rust-bench"

ensure_native_bins() {
  if [[ ! -x "$BLOOD_BIN" ]]; then
    echo "==> Building Blood native (BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full)..."
    (cd "$ROOT" && BLOOD_CPU=x86-64-v3 "$BLOOD_026" build dust_bench_cli.main --release --opt 3 --lto full -o "$BLOOD_BIN")
  fi
  if [[ ! -x "$RUST_BIN" ]]; then
    echo "==> Building Rust native (RUSTFLAGS=-C target-cpu=x86-64-v3 --release)..."
    RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release --manifest-path "$ROOT/rust-bench/Cargo.toml"
  fi
}

run_rom_section() {
  local tmp_dir blood_out rust_out parity report_status i label
  tmp_dir="$(mktemp -d)"
  blood_out="$tmp_dir/blood.out"
  rust_out="$tmp_dir/rust.out"
  : > "$blood_out"
  : > "$rust_out"
  echo "==> Benchmarking DS ROM: $ROM (frames=$ROM_FRAMES, runs=$RUNS interleaved)"
  for ((i = 0; i < RUNS; i++)); do
    local order=("blood" "rust")
    if ((i % 2 == 1)); then
      order=("rust" "blood")
    fi
    for label in "${order[@]}"; do
      if [[ "$label" == "blood" ]]; then
        "$BLOOD_BIN" --rom "$ROM" --frames "$ROM_FRAMES" >> "$blood_out"
      else
        "$RUST_BIN" --rom "$ROM" --frames "$ROM_FRAMES" >> "$rust_out"
      fi
    done
  done

  parity="PASS"
  if ! python3 "$ROOT/tools/compare_roms.py" \
    --rom "$ROM" --frames "$ROM_FRAMES" \
    --blood-bin "$BLOOD_BIN" --rust-bin "$RUST_BIN" --require-all; then
    parity="FAIL"
  fi
  echo

  report_status=0
  python3 "$ROOT/report.py" \
    --rom-blood-out "$blood_out" \
    --rom-rust-out "$rust_out" \
    --rom-label "$ROM" \
    --rom-frames "$ROM_FRAMES" \
    --rom-parity "$parity" || report_status=$?
  rm -rf "$tmp_dir"
  if [[ "$parity" != "PASS" ]]; then
    echo "error: ROM parity check failed" >&2
    return 2
  fi
  return "$report_status"
}

run_rom_homebrew_section() {
  local roms_dir="$ROOT/target/roms"
  local rom_names=(homebrew_ds.nds homebrew_ds_bg4.nds homebrew_ds_obj.nds homebrew_ds_affine.nds homebrew_ds_3d.nds)
  local tmp_dir manifest name rom blood_out rust_out parity i label
  local order=()
  local status=0
  tmp_dir="$(mktemp -d)"
  manifest="$tmp_dir/manifest.tsv"
  : > "$manifest"

  echo "==> Generating deterministic homebrew test ROMs in $roms_dir..."
  python3 "$ROOT/tools/gen_homebrew_roms.py" "$roms_dir"
  echo

  for name in "${rom_names[@]}"; do
    rom="$roms_dir/$name"
    if [[ ! -f "$rom" ]]; then
      echo "error: ROM not found: $rom" >&2
      rm -rf "$tmp_dir"
      return 2
    fi
    blood_out="$tmp_dir/$name.blood.out"
    rust_out="$tmp_dir/$name.rust.out"
    : > "$blood_out"
    : > "$rust_out"
    echo "==> Benchmarking DS ROM: $rom (frames=$ROM_FRAMES, runs=$RUNS interleaved)"
    for ((i = 0; i < RUNS; i++)); do
      order=("blood" "rust")
      if ((i % 2 == 1)); then
        order=("rust" "blood")
      fi
      for label in "${order[@]}"; do
        if [[ "$label" == "blood" ]]; then
          "$BLOOD_BIN" --rom "$rom" --frames "$ROM_FRAMES" >> "$blood_out"
        else
          "$RUST_BIN" --rom "$rom" --frames "$ROM_FRAMES" >> "$rust_out"
        fi
      done
    done
    parity="PASS"
    if ! python3 "$ROOT/tools/compare_roms.py" \
      --rom "$rom" --frames "$ROM_FRAMES" \
      --blood-bin "$BLOOD_BIN" --rust-bin "$RUST_BIN" --require-all; then
      parity="FAIL"
    fi
    printf '%s\t%s\t%s\t%s\n' "$rom" "$blood_out" "$rust_out" "$parity" >> "$manifest"
  done
  echo

  python3 "$ROOT/report.py" \
    --rom-manifest "$manifest" \
    --rom-frames "$ROM_FRAMES" || status=$?
  rm -rf "$tmp_dir"
  if [[ "$status" -ne 0 ]]; then
    echo "error: homebrew ROM parity check failed" >&2
    return 2
  fi
  return 0
}

if [[ "$ROM_HOMEBREW" -eq 1 ]]; then
  ensure_native_bins
  echo
  run_rom_homebrew_section
  exit $?
fi

if [[ "$ROM_ONLY" -eq 1 ]]; then
  ensure_native_bins
  echo
  run_rom_section
  exit $?
fi

if [[ "$SUITE" == "homebrew" ]]; then
  ensure_native_bins
  ROMS_DIR="$ROOT/target/roms"
  echo "==> Generating deterministic homebrew test ROMs in $ROMS_DIR..."
  python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR"
  echo
  python3 "$ROOT/report.py" \
    --suite homebrew \
    --runs "$RUNS" \
    --roms-dir "$ROMS_DIR" \
    --frames "$HOMEBREW_FRAMES" \
    --blood-bin "$BLOOD_BIN" \
    --rust-bin "$RUST_BIN"
  if [[ -n "$ROM" ]]; then
    echo
    run_rom_section
  fi
  exit 0
fi

echo "==> Typechecking Blood workspace..."
t0="$(now_s)"
(cd "$ROOT" && "$BLOOD_026" check)
t1="$(now_s)"
BLOOD_CHECK_S="$(elapsed_s "$t0" "$t1")"

echo "==> Typechecking Rust harness..."
t0="$(now_s)"
cargo check --manifest-path "$ROOT/rust-bench/Cargo.toml"
t1="$(now_s)"
RUST_CHECK_S="$(elapsed_s "$t0" "$t1")"

BLOOD_BIN="$ROOT/target/dust-blood-bench"
echo "==> Building Blood native (BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full)..."
t0="$(now_s)"
(cd "$ROOT" && BLOOD_CPU=x86-64-v3 "$BLOOD_026" build dust_bench_cli.main --release --opt 3 --lto full -o "$BLOOD_BIN")
t1="$(now_s)"
BLOOD_BUILD_S="$(elapsed_s "$t0" "$t1")"

WASM_PATH="$ROOT/target/dust_wasm_bench.wasm"
WASM_BUILD_S="0"
WASM_SIZE=0
WASM_GZIP_SIZE=0
E2E_WASM_PATH="$ROOT/target/dust_blood.wasm"
E2E_WASM_BUILD_S="0"
E2E_WASM_SIZE=0
E2E_WASM_GZIP_SIZE=0
if [[ "$SKIP_WASM" -eq 0 ]]; then
  echo "==> Building Blood WASM smoke (wasm32-unknown-unknown --emit cdylib --opt 3 --lto full)..."
  t0="$(now_s)"
  (cd "$ROOT" && "$BLOOD_026" build dust_wasm_bench --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o "$WASM_PATH")
  t1="$(now_s)"
  WASM_BUILD_S="$(elapsed_s "$t0" "$t1")"
  WASM_SIZE="$(wc -c < "$WASM_PATH" | tr -d ' ')"
  WASM_GZIP_SIZE="$(gzip -9 -c "$WASM_PATH" | wc -c | tr -d ' ')"

  echo "==> Building Blood WASM full cores (dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full)..."
  t0="$(now_s)"
  (cd "$ROOT" && "$BLOOD_026" build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o "$E2E_WASM_PATH")
  t1="$(now_s)"
  E2E_WASM_BUILD_S="$(elapsed_s "$t0" "$t1")"
  E2E_WASM_SIZE="$(wc -c < "$E2E_WASM_PATH" | tr -d ' ')"
  E2E_WASM_GZIP_SIZE="$(gzip -9 -c "$E2E_WASM_PATH" | wc -c | tr -d ' ')"
fi

RUST_BIN="$ROOT/rust-bench/target/release/dust-rust-bench"
echo "==> Building Rust native (RUSTFLAGS=-C target-cpu=x86-64-v3 --release)..."
t0="$(now_s)"
RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release --manifest-path "$ROOT/rust-bench/Cargo.toml"
t1="$(now_s)"
RUST_BUILD_S="$(elapsed_s "$t0" "$t1")"

echo "==> Running Blood correctness verification (--verify)..."
"$BLOOD_BIN" --verify
echo

BLOOD_SIZE="$(wc -c < "$BLOOD_BIN" | tr -d ' ')"
BLOOD_STRIPPED="$(stripped_size "$BLOOD_BIN")"
RUST_SIZE="$(wc -c < "$RUST_BIN" | tr -d ' ')"
RUST_STRIPPED="$(stripped_size "$RUST_BIN")"

REPORT_ARGS=(
  --runs "$RUNS"
  --suite "$SUITE"
  --blood-bin "$BLOOD_BIN"
  --rust-bin "$RUST_BIN"
  --blood-check-s "$BLOOD_CHECK_S"
  --rust-check-s "$RUST_CHECK_S"
  --blood-build-s "$BLOOD_BUILD_S"
  --rust-build-s "$RUST_BUILD_S"
  --blood-size "$BLOOD_SIZE"
  --blood-stripped "$BLOOD_STRIPPED"
  --rust-size "$RUST_SIZE"
  --rust-stripped "$RUST_STRIPPED"
)

if [[ "$SKIP_WASM" -eq 0 ]]; then
  REPORT_ARGS+=(
    --wasm-path "$WASM_PATH"
    --wasm-runner "$ROOT/packages/wasm-bench/run_wasm.mjs"
    --wasm-build-s "$WASM_BUILD_S"
    --wasm-size "$WASM_SIZE"
    --wasm-gzip-size "$WASM_GZIP_SIZE"
    --e2e-wasm-path "$E2E_WASM_PATH"
    --e2e-wasm-runner "$ROOT/packages/wasm/run_e2e_wasm.mjs"
    --e2e-wasm-build-s "$E2E_WASM_BUILD_S"
    --e2e-wasm-size "$E2E_WASM_SIZE"
    --e2e-wasm-gzip-size "$E2E_WASM_GZIP_SIZE"
  )
else
  REPORT_ARGS+=(--skip-wasm)
fi

python3 "$ROOT/report.py" "${REPORT_ARGS[@]}"

if [[ -n "$ROM" ]]; then
  echo
  run_rom_section
fi
