#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
CC="${CC:-cc}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror ${CFLAGS:-} \
    -DDUST_GAMEPAD_TEST -I"$DIR/c" \
    "$DIR/c/evdev_gamepad.c" "$DIR/c/test_gamepad.c" \
    -o "$OUT/test_gamepad"
"$OUT/test_gamepad"
