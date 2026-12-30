#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
WGPU_PREFIX="${WGPU_NATIVE_PREFIX:-}"
CC="${CC:-clang}"
if [[ -z "${AR:-}" ]]; then
    if command -v llvm-ar >/dev/null 2>&1; then AR=llvm-ar; else AR=ar; fi
fi
NM="${NM:-nm}"
BUILD_LIB="${BUILD_LIB:-0}"
OUT=""

for arg in "$@"; do
    case "$arg" in
        --lib) BUILD_LIB=1 ;;
        --test) BUILD_LIB=0 ;;
        -h|--help)
            echo "usage: $0 [--test|--lib] [out-dir]"
            echo "  --test (default)  build and run c/test_dust_gpu.c"
            echo "  --lib             build static libdust_gpu.a, header, and dust_gpu.pc"
            echo "  BUILD_LIB=1 behaves like --lib; WGPU_NATIVE_PREFIX overrides wgpu-native"
            exit 0
            ;;
        -*) echo "unknown option: $arg" >&2; exit 2 ;;
        *) OUT="$arg" ;;
    esac
done
OUT="${OUT:-$DIR/build}"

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

mkdir -p "$OUT"

if [[ "$BUILD_LIB" == "1" ]]; then
    OBJ="$OUT/dust_gpu.o"
    HOST_OBJ="$OUT/dust_gpu_host.o"
    LIB="$OUT/libdust_gpu.a"
    "$CC" -std=c11 -O2 -Wall -Wextra -Werror -fPIC \
        -I"$DIR/c" -I"$WGPU_PREFIX/include" \
        -c "$DIR/c/dust_gpu.c" -o "$OBJ"
    "$CC" -std=c11 -O2 -Wall -Wextra -Werror -fPIC \
        -I"$DIR/c" -I"$WGPU_PREFIX/include" \
        -c "$DIR/c/dust_gpu_host.c" -o "$HOST_OBJ"
    mkdir -p "$OUT/include"
    cp "$DIR/c/dust_gpu.h" "$OUT/include/dust_gpu.h"
    cp "$DIR/c/dust_gpu_host.h" "$OUT/include/dust_gpu_host.h"
    rm -f "$LIB"
    "$AR" rcs "$LIB" "$OBJ" "$HOST_OBJ"
    cat > "$OUT/dust_gpu.pc" <<EOF
prefix=\${pcfiledir}
libdir=\${prefix}
includedir=\${prefix}/include
wgpu_prefix=$WGPU_PREFIX

Name: dust_gpu
Description: Dust headless GPU host C library (wgpu-native v29)
Version: 0.1.0
Cflags: -I\${includedir} -I\${wgpu_prefix}/include
Libs: -L\${libdir} -ldust_gpu
Libs.private: \${wgpu_prefix}/lib/libwgpu_native.a -lm -ldl -lpthread
EOF

    # Self-check: only our objects in the archive, key API defined, no wgpu-native objects/symbols.
    members="$("$AR" t "$LIB")"
    if [[ "$members" != $'dust_gpu.o\ndust_gpu_host.o' ]]; then
        echo "error: unexpected archive members: $members" >&2
        exit 1
    fi
    symbols="$("$NM" -g --defined-only "$LIB")"
    if ! grep -q ' T dust_gpu_create$' <<<"$symbols" || ! grep -q ' T dust_gpu_render_scene_ex_ffi$' <<<"$symbols" || ! grep -q ' T dust_gpu_host_create$' <<<"$symbols" || ! grep -q ' T dust_gpu_host_present_rgba_u32$' <<<"$symbols" || ! grep -q ' T dust_gpu_host_last_error$' <<<"$symbols"; then
        echo "error: expected dust_gpu symbols missing from $LIB" >&2
        exit 1
    fi
    if grep -qE '[[:space:]][A-Za-z] [^[:space:]]*[Ww][Gg][Pp][Uu][^[:space:]]*$' <<<"$symbols"; then
        echo "error: wgpu-native object leaked into $LIB" >&2
        exit 1
    fi
    rm -f "$OBJ" "$HOST_OBJ"
    echo "built $LIB ($(wc -c < "$LIB") bytes), $OUT/include/dust_gpu.h, $OUT/include/dust_gpu_host.h, $OUT/dust_gpu.pc"
    exit 0
fi

"$CC" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$DIR/c" -I"$WGPU_PREFIX/include" \
    "$DIR/c/dust_gpu.c" "$DIR/c/dust_gpu_host.c" "$DIR/c/test_dust_gpu.c" \
    "$WGPU_PREFIX/lib/libwgpu_native.a" \
    -lm -ldl -lpthread \
    -o "$OUT/test_dust_gpu"
"$OUT/test_dust_gpu"
