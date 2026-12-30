#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
CC="${CC:-cc}"
OUT="${1:-$DIR/build}"

mkdir -p "$OUT"
case "$(uname -s)" in
    Linux*)
        ALSA_CFLAGS="$(pkg-config --cflags alsa 2>/dev/null || true)"
        ALSA_LIBS="$(pkg-config --libs alsa 2>/dev/null || echo -lasound)"
        "$CC" -std=c11 -O2 -Wall -Wextra -Werror $ALSA_CFLAGS \
            -I"$DIR/c" \
            "$DIR/c/desktop_audio_alsa.c" "$DIR/c/test_desktop_audio.c" \
            $ALSA_LIBS -lpthread \
            -o "$OUT/test_desktop_audio"
        DESKTOP_AUDIO_PCM="${DESKTOP_AUDIO_PCM:-null}" "$OUT/test_desktop_audio"
        ;;
esac

"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$DIR/c" \
    "$DIR/c/desktop_audio_null.c" "$DIR/c/test_desktop_audio_null.c" \
    -o "$OUT/test_desktop_audio_null"
"$OUT/test_desktop_audio_null"
