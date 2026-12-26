#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if ! command -v blood >/dev/null 2>&1 && [[ -x "$HOME/.blood/bin/blood" ]]; then
  export PATH="$HOME/.blood/bin:$PATH"
fi

RUNS=5
RUNS_EXPLICIT=0
HOMEBREW_FRAMES=30
SUITE="all"
SKIP_WASM=0

while [[ $# -gt 0 ]]; do
  case "$1" in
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
      echo "usage: ./bench.sh [--runs N] [--suite all|ds|3ds|switch|e2e|homebrew] [--homebrew] [--skip-wasm]"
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

if [[ "$SUITE" == "homebrew" && "$RUNS_EXPLICIT" -eq 0 ]]; then
  RUNS=1
fi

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
echo "- blood: $(blood --version 2>&1 | head -n 1)"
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

if [[ "$SUITE" == "homebrew" ]]; then
  if [[ ! -x "$BLOOD_BIN" ]]; then
    echo "==> Building Blood native (BLOOD_CPU=x86-64-v3 --release --opt 3 --lto full)..."
    (cd "$ROOT" && BLOOD_CPU=x86-64-v3 blood build dust_bench_cli.main --release --opt 3 --lto full -o "$BLOOD_BIN")
  fi
  if [[ ! -x "$RUST_BIN" ]]; then
    echo "==> Building Rust native (RUSTFLAGS=-C target-cpu=x86-64-v3 --release)..."
    RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release --manifest-path "$ROOT/rust-bench/Cargo.toml"
  fi
  ROMS_DIR="$ROOT/target/roms"
  echo "==> Generating deterministic homebrew test ROMs in $ROMS_DIR..."
  python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR"
  echo
  exec python3 "$ROOT/report.py" \
    --suite homebrew \
    --runs "$RUNS" \
    --roms-dir "$ROMS_DIR" \
    --frames "$HOMEBREW_FRAMES" \
    --blood-bin "$BLOOD_BIN" \
    --rust-bin "$RUST_BIN"
fi

echo "==> Typechecking Blood workspace..."
t0="$(now_s)"
(cd "$ROOT" && blood check)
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
(cd "$ROOT" && BLOOD_CPU=x86-64-v3 blood build dust_bench_cli.main --release --opt 3 --lto full -o "$BLOOD_BIN")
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
  echo "==> Building Blood WASM smoke (wasm32-unknown-unknown --emit cdylib --opt z)..."
  t0="$(now_s)"
  (cd "$ROOT" && blood build dust_wasm_bench --target wasm32-unknown-unknown --emit cdylib --opt z -o "$WASM_PATH")
  t1="$(now_s)"
  WASM_BUILD_S="$(elapsed_s "$t0" "$t1")"
  WASM_SIZE="$(wc -c < "$WASM_PATH" | tr -d ' ')"
  WASM_GZIP_SIZE="$(gzip -9 -c "$WASM_PATH" | wc -c | tr -d ' ')"

  echo "==> Building Blood WASM full cores (dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt z)..."
  t0="$(now_s)"
  (cd "$ROOT" && blood build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt z -o "$E2E_WASM_PATH")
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
