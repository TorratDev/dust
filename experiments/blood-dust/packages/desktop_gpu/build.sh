#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
WGPU_PREFIX="${WGPU_NATIVE_PREFIX:-/tmp/opencode/wgpu-native}"
CC="${CC:-clang}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$DIR/c" -I"$WGPU_PREFIX/include" \
    "$DIR/c/dust_gpu.c" "$DIR/c/test_dust_gpu.c" \
    "$WGPU_PREFIX/lib/libwgpu_native.a" \
    -lm -ldl -lpthread \
    -o "$OUT/test_dust_gpu"
"$OUT/test_dust_gpu"
