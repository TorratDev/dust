#!/usr/bin/env bash
set -euo pipefail

# Cross-compile Blood's `dust_cabi` package into an Android `libdust_blood_core.so`
# and stage it under `jniLibs/<abi>/libdust_blood_core.so`.
#
# Verified against `blood 0.0.23 (#304e45c1)`:
# - Supported Android target: `android-arm64` (aliases: `aarch64-linux-android`,
#   `aarch64-linux-android28`, `aarch64-unknown-linux-android28`) -> API 28.
# - `--emit cdylib` is supported; `--emit staticlib` is rejected for Android.
# - `x86_64` Android targets (`android-x64`, `x86_64-linux-android`,
#   `x86_64-unknown-linux-android`, `x86_64-unknown-linux-android28`) and
#   `armv7-linux-androideabi` are currently rejected by `blood 0.0.23`.

CHECK_ONLY=0
ABI="arm64-v8a"
API_LEVEL=28
OUT_DIR=""

usage() {
    cat <<'EOF'
Usage: build_blood_android.sh [options]

Options:
  --check              Validate workspace, blood, dust_cabi, and NDK env vars,
                       print the exact cross-compile plan, and exit 0
                       (reports READY or MISSING_NDK_SYSROOT).
  --abi <abi>          Target Android ABI: arm64-v8a (default) or x86_64
                       (note: blood 0.0.23 only supports arm64-v8a).
  --api <level>        Android API level (default: 28; Blood requires >= 28).
  --out-dir <dir>      Base jniLibs output directory
                       (default: frontend/android/app/src/main/jniLibs).
  -h, --help           Show this help text.
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --check)
            CHECK_ONLY=1
            shift
            ;;
        --abi)
            [[ $# -ge 2 ]] || { echo "error: --abi requires a value" >&2; exit 2; }
            ABI="$2"
            shift 2
            ;;
        --abi=*)
            ABI="${1#*=}"
            shift
            ;;
        --api)
            [[ $# -ge 2 ]] || { echo "error: --api requires a value" >&2; exit 2; }
            API_LEVEL="$2"
            shift 2
            ;;
        --api=*)
            API_LEVEL="${1#*=}"
            shift
            ;;
        --out-dir)
            [[ $# -ge 2 ]] || { echo "error: --out-dir requires a value" >&2; exit 2; }
            OUT_DIR="$2"
            shift 2
            ;;
        --out-dir=*)
            OUT_DIR="${1#*=}"
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument '$1'" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if ! [[ "$API_LEVEL" =~ ^[0-9]+$ ]]; then
    echo "error: --api must be a positive integer (got '$API_LEVEL')" >&2
    exit 2
fi

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../../.." && pwd)"
BLOOD_WORKSPACE="${REPO_ROOT}/experiments/blood-dust"
CABI_PKG="${BLOOD_WORKSPACE}/packages/cabi"
CABI_MANIFEST="${CABI_PKG}/package.blood"

if [[ -z "$OUT_DIR" ]]; then
    OUT_DIR="${REPO_ROOT}/frontend/android/app/src/main/jniLibs"
fi

if [[ -d "${HOME}/.blood/bin" ]]; then
    export PATH="${HOME}/.blood/bin:${PATH}"
fi

# Validate required repository paths and Blood toolchain first.
if [[ ! -f "${BLOOD_WORKSPACE}/workspace.blood" ]]; then
    echo "error: missing Blood workspace file: ${BLOOD_WORKSPACE}/workspace.blood" >&2
    exit 1
fi
if [[ ! -f "$CABI_MANIFEST" ]]; then
    echo "error: missing dust_cabi manifest: ${CABI_MANIFEST}" >&2
    exit 1
fi
if ! grep -Eq 'name:[[:space:]]*"dust_cabi"' "$CABI_MANIFEST"; then
    echo "error: ${CABI_MANIFEST} does not declare package \"dust_cabi\"" >&2
    exit 1
fi
if ! command -v blood >/dev/null 2>&1; then
    echo "error: 'blood' not found on PATH (expected \$HOME/.blood/bin/blood)" >&2
    exit 1
fi

BLOOD_VERSION="$(blood --version 2>&1 | head -n 1)"

case "$ABI" in
    arm64-v8a)
        BLOOD_TARGET="android-arm64"
        LLVM_TRIPLE="aarch64-linux-android"
        TARGET_SUPPORTED_BY_BLOOD=1
        ;;
    x86_64)
        BLOOD_TARGET="x86_64-linux-android"
        LLVM_TRIPLE="x86_64-linux-android"
        TARGET_SUPPORTED_BY_BLOOD=0
        ;;
    *)
        echo "error: unsupported ABI '${ABI}' (expected arm64-v8a or x86_64)" >&2
        exit 2
        ;;
esac

CLANG_NAME="${LLVM_TRIPLE}${API_LEVEL}-clang"
OUT_SO="${OUT_DIR}/${ABI}/libdust_blood_core.so"

# Locate NDK from ANDROID_NDK_HOME, NDK_HOME, or ANDROID_HOME/ndk/<latest>.
NDK_ROOT=""
NDK_SOURCE=""
if [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
    NDK_ROOT="$ANDROID_NDK_HOME"
    NDK_SOURCE="ANDROID_NDK_HOME"
elif [[ -n "${NDK_HOME:-}" ]]; then
    NDK_ROOT="$NDK_HOME"
    NDK_SOURCE="NDK_HOME"
elif [[ -n "${ANDROID_HOME:-}" && -d "${ANDROID_HOME}/ndk" ]]; then
    latest_ndk="$(ls -1 "${ANDROID_HOME}/ndk" 2>/dev/null | sort -V | tail -n 1 || true)"
    if [[ -n "$latest_ndk" ]]; then
        NDK_ROOT="${ANDROID_HOME}/ndk/${latest_ndk}"
        NDK_SOURCE="ANDROID_HOME/ndk"
    fi
fi

# Determine host prebuilt LLVM toolchain directory name.
detect_host_tag() {
    local os arch
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os" in
        Linux)
            echo "linux-x86_64"
            ;;
        Darwin)
            if [[ "$arch" == "arm64" ]]; then
                echo "darwin-arm64"
            else
                echo "darwin-x86_64"
            fi
            ;;
        MINGW*|MSYS*|CYGWIN*)
            echo "windows-x86_64"
            ;;
        *)
            echo "linux-x86_64"
            ;;
    esac
}

HOST_TAG="$(detect_host_tag)"
LLVM_DIR=""
if [[ -n "$NDK_ROOT" ]]; then
    LLVM_DIR="${NDK_ROOT}/toolchains/llvm/prebuilt/${HOST_TAG}"
    if [[ ! -d "$LLVM_DIR" && "$HOST_TAG" == "darwin-arm64" && -d "${NDK_ROOT}/toolchains/llvm/prebuilt/darwin-x86_64" ]]; then
        LLVM_DIR="${NDK_ROOT}/toolchains/llvm/prebuilt/darwin-x86_64"
    fi
fi

MISSING_ITEMS=()
if [[ -z "$NDK_ROOT" ]]; then
    MISSING_ITEMS+=("ANDROID_NDK_HOME/NDK_HOME (not set, and no NDK under ANDROID_HOME/ndk)")
elif [[ ! -d "$NDK_ROOT" ]]; then
    MISSING_ITEMS+=("NDK root directory missing: ${NDK_ROOT}")
else
    if [[ ! -d "$LLVM_DIR" ]]; then
        MISSING_ITEMS+=("LLVM prebuilt directory missing: ${LLVM_DIR}")
    fi
    CLANG_BIN="${LLVM_DIR}/bin/${CLANG_NAME}"
    LD_LLD="${LLVM_DIR}/bin/ld.lld"
    SYSROOT_INCLUDE="${LLVM_DIR}/sysroot/usr/include"
    CRTBEGIN_SO="${LLVM_DIR}/sysroot/usr/lib/${LLVM_TRIPLE}/${API_LEVEL}/crtbegin_so.o"

    [[ -x "$CLANG_BIN" ]] || MISSING_ITEMS+=("clang wrapper missing or not executable: ${CLANG_BIN}")
    [[ -x "$LD_LLD" ]] || MISSING_ITEMS+=("ld.lld missing or not executable: ${LD_LLD}")
    [[ -d "$SYSROOT_INCLUDE" ]] || MISSING_ITEMS+=("sysroot headers missing: ${SYSROOT_INCLUDE}")
    [[ -f "$CRTBEGIN_SO" ]] || MISSING_ITEMS+=("API ${API_LEVEL} crtbegin_so.o missing: ${CRTBEGIN_SO}")
fi

DISPLAY_NDK="${NDK_ROOT:-<ANDROID_NDK_HOME>}"
DISPLAY_CC="${NDK_ROOT:+${LLVM_DIR}/bin/${CLANG_NAME}}"
DISPLAY_CC="${DISPLAY_CC:-<ANDROID_NDK_HOME>/toolchains/llvm/prebuilt/${HOST_TAG}/bin/${CLANG_NAME}}"

echo "=== Blood Android Cross-Compile Plan ==="
echo "blood:         ${BLOOD_VERSION} ($(command -v blood))"
echo "workspace:     ${BLOOD_WORKSPACE}"
echo "package:       dust_cabi (${CABI_MANIFEST})"
echo "abi / api:     ${ABI} / android-${API_LEVEL} (host prebuilt: ${HOST_TAG})"
echo "blood target:  ${BLOOD_TARGET} (emit: cdylib; staticlib unsupported on Android)"
echo "ndk root:      ${NDK_ROOT:-<not found>} ${NDK_SOURCE:+(via ${NDK_SOURCE})}"
echo "stage output:  ${OUT_SO}"
echo "command plan:"
echo "  ANDROID_NDK_HOME=\"${DISPLAY_NDK}\" \\"
echo "  BLOOD_CC=\"${DISPLAY_CC}\" \\"
echo "  blood build packages/cabi --emit cdylib --release --target ${BLOOD_TARGET} -o \"${OUT_SO}\""
echo "  (cwd: ${BLOOD_WORKSPACE})"
echo "note:          keep default Android Rust crate pinned to ndk api-level-26 for CI;"
echo "               bundle Blood cdylib with minSdk 28+ (api-level-28)."
if [[ "$TARGET_SUPPORTED_BY_BLOOD" -eq 0 ]]; then
    echo "note:          blood 0.0.23 does not recognize x86_64 Android target triples"
    echo "               (android-x64, x86_64-linux-android, x86_64-unknown-linux-android*)."
    echo "               x86_64-linux-android${API_LEVEL}-clang is checked for future toolchain readiness only."
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
    if [[ ${#MISSING_ITEMS[@]} -eq 0 ]]; then
        if [[ "$API_LEVEL" -lt 28 ]]; then
            echo "warning: requested API ${API_LEVEL} is below Blood's required minimum API 28"
        fi
        echo "STATUS: READY"
    else
        echo "missing NDK prerequisites:"
        for item in "${MISSING_ITEMS[@]}"; do
            echo "  - ${item}"
        done
        echo "STATUS: MISSING_NDK_SYSROOT"
    fi
    exit 0
fi

if [[ "$API_LEVEL" -lt 28 ]]; then
    echo "error: Blood 0.0.23 requires Android API level 28+ (got ${API_LEVEL})" >&2
    exit 1
fi

if [[ "$TARGET_SUPPORTED_BY_BLOOD" -eq 0 ]]; then
    echo "error: blood 0.0.23 does not support ABI '${ABI}' (${BLOOD_TARGET}); only arm64-v8a (android-arm64) is supported" >&2
    exit 1
fi

if [[ ${#MISSING_ITEMS[@]} -ne 0 ]]; then
    echo "error: cannot cross-compile; missing Android NDK prerequisites:" >&2
    for item in "${MISSING_ITEMS[@]}"; do
        echo "  - ${item}" >&2
    done
    exit 1
fi

mkdir -p "$(dirname -- "$OUT_SO")"
echo "=== Building dust_cabi for ${ABI} (API ${API_LEVEL}) ==="
(
    cd -- "$BLOOD_WORKSPACE"
    ANDROID_NDK_HOME="$NDK_ROOT" \
    BLOOD_CC="${LLVM_DIR}/bin/${CLANG_NAME}" \
    blood build packages/cabi --emit cdylib --release --target "$BLOOD_TARGET" -o "$OUT_SO"
)

echo "staged: ${OUT_SO}"
echo "jniLibs staging path: jniLibs/${ABI}/libdust_blood_core.so"
