#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$DIR/../.." && pwd)"
GPU_DIR="$ROOT/packages/desktop_gpu"
WGPU_PREFIX="${WGPU_NATIVE_PREFIX:-}"
CC="${CC:-clang}"
OUT="${1:-$DIR/build}"
TARGET="$ROOT/target"
LIB="${DUST_BLOOD_CORE_LIB:-$TARGET/libdust_blood_core.so}"
HEADER="$TARGET/dust_core.h"
ROMS_DIR="${DUST_ROMS_DIR:-$TARGET/roms}"

if [[ -z "$WGPU_PREFIX" ]]; then
    for candidate in /tmp/opencode/wgpu-native /usr/local /usr; do
        if [[ -f "$candidate/lib/libwgpu_native.a" && -d "$candidate/include" ]]; then
            WGPU_PREFIX="$candidate"
            break
        fi
    done
fi
if [[ -z "$WGPU_PREFIX" || ! -f "$WGPU_PREFIX/lib/libwgpu_native.a" || ! -d "$WGPU_PREFIX/include" ]]; then
    echo "error: wgpu-native not found; set WGPU_NATIVE_PREFIX (expected include/ and lib/libwgpu_native.a)" >&2
    exit 1
fi

if [[ ! -f "$LIB" || ! -f "$HEADER" ]]; then
    BLOOD_BIN="${BLOOD_BIN:-}"
    if [[ -z "$BLOOD_BIN" ]]; then
        if [[ -x "/tmp/opencode/bloodtc/.toolchain/0.0.26/blood" ]]; then
            BLOOD_BIN="/tmp/opencode/bloodtc/.toolchain/0.0.26/blood"
        elif command -v blood >/dev/null 2>&1; then
            BLOOD_BIN="$(command -v blood)"
        elif [[ -x "$HOME/.blood/bin/blood" ]]; then
            BLOOD_BIN="$HOME/.blood/bin/blood"
        else
            echo "error: blood toolchain not found; set BLOOD_BIN" >&2
            exit 1
        fi
    fi
    export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"
    if [[ -z "${BLOOD_STD_STORE:-}" && -d "/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store" ]]; then
        export BLOOD_STD_STORE="/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store"
    fi
    (cd "$ROOT" && "$BLOOD_BIN" build dust_cabi --release --opt 3 --lto full \
        --emit cdylib --emit-header="$HEADER" -o "$LIB")
fi

ROM_FILES=(
    homebrew_ds.nds
    homebrew_ds_bg4.nds
    homebrew_ds_obj.nds
    homebrew_ds_affine.nds
    homebrew_ds_3d.nds
)
need_roms=0
for rom in "${ROM_FILES[@]}"; do
    [[ -f "$ROMS_DIR/$rom" ]] || need_roms=1
done
if [[ "$need_roms" -ne 0 ]]; then
    python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR" >/dev/null
fi

mkdir -p "$OUT"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$GPU_DIR/c" -I"$TARGET" -I"$WGPU_PREFIX/include" \
    "$GPU_DIR/c/dust_gpu.c" "$GPU_DIR/c/dust_gpu_host.c" \
    "$DIR/tests/test_gpu_integration.c" \
    "$LIB" -Wl,-rpath,"$(dirname "$LIB")" \
    "$WGPU_PREFIX/lib/libwgpu_native.a" \
    -lm -ldl -lpthread \
    -o "$OUT/test_gpu_integration"
"$OUT/test_gpu_integration" "$ROMS_DIR"
