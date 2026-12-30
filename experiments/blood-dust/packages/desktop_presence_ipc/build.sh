#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
CC="${CC:-cc}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
case "$(uname -s)" in
    Linux*)
        "$CC" -std=c11 -O2 -Wall -Wextra -Werror \
            -I"$DIR/c" \
            "$DIR/c/discord_ipc.c" "$DIR/tests/test_discord_ipc.c" \
            -lpthread \
            -o "$OUT/test_discord_ipc"
        "$OUT/test_discord_ipc"
        ;;
esac

"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$DIR/c" \
    "$DIR/c/discord_ipc_null.c" "$DIR/tests/test_discord_ipc_null.c" \
    -o "$OUT/test_discord_ipc_null"
"$OUT/test_discord_ipc_null"
