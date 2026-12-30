#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$DIR/../.." && pwd)"
OUT="${1:-$DIR/build}"
CC="${CC:-cc}"

LIB="${DUST_BLOOD_CORE_LIB:-$ROOT/target/libdust_blood_core.so}"
HEADER="$ROOT/target/dust_core.h"

if [[ ! -f "$LIB" || ! -f "$HEADER" ]]; then
    BLOOD_BIN="${BLOOD_BIN:-}"
    if [[ -z "$BLOOD_BIN" ]]; then
        if command -v blood >/dev/null 2>&1; then
            BLOOD_BIN="$(command -v blood)"
        elif [[ -x "$HOME/.blood/bin/blood" ]]; then
            BLOOD_BIN="$HOME/.blood/bin/blood"
        elif [[ -x "/tmp/opencode/bloodtc/.toolchain/0.0.26/blood" ]]; then
            BLOOD_BIN="/tmp/opencode/bloodtc/.toolchain/0.0.26/blood"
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

mkdir -p "$OUT"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror -DDUST_JNI_USE_STUB \
    -I"$DIR/c" -I"$DIR/tests" -I"$ROOT/target" \
    "$DIR/c/dust_jni.c" \
    "$DIR/tests/jni_stub.c" \
    "$DIR/tests/test_jni_stub.c" \
    "$LIB" -Wl,-rpath,"$(dirname "$LIB")" \
    -o "$OUT/test_jni_stub"

ROM="$ROOT/target/roms/homebrew_ds.nds"
if [[ -f "$ROM" ]]; then
    "$OUT/test_jni_stub" "$ROM"
else
    "$OUT/test_jni_stub"
fi
