#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
CC="${CC:-cc}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$DIR/c" \
    "$DIR/c/control_socket.c" "$DIR/tests/test_control_socket.c" \
    -lpthread \
    -o "$OUT/test_control_socket"
"$OUT/test_control_socket"
