#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
CC="${CC:-cc}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
case "$(uname -s)" in
    Linux*)
        "$CC" -std=c11 -O2 -Wall -Wextra -Werror ${CFLAGS:-} \
            -DDUST_GAMEPAD_TEST -I"$DIR/c" \
            "$DIR/c/evdev_gamepad.c" "$DIR/c/test_gamepad.c" \
            -o "$OUT/test_gamepad"
        "$OUT/test_gamepad"
        ;;
esac

"$CC" -std=c11 -O2 -Wall -Wextra -Werror ${CFLAGS:-} \
    -I"$DIR/c" \
    "$DIR/c/gamepad_null.c" "$DIR/c/test_gamepad_null.c" \
    -o "$OUT/test_gamepad_null"
"$OUT/test_gamepad_null"
