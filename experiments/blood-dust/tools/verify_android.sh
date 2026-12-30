#!/usr/bin/env bash
# F4 Android offline verification: static host checks + JNI host stub against the
# Blood C ABI. No Android SDK, NDK, Gradle or Kotlin compiler is used.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_BUILD=0

usage() {
  cat <<'EOF'
usage: tools/verify_android.sh [--skip-build]

Offline Android verification only: runs platform/android/check_static.py,
the packages/android_jni host stub, and platform/android/build_apk.sh
syntax/--help/--check preflight. No Android SDK/NDK/Gradle build is run.

  --skip-build   Reuse existing target/libdust_blood_core.so and
                 target/dust_core.h; still compile and run the JNI host stub.
  -h, --help     Show this help.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

# Prefer the verified Blood 0.0.26 toolchain when present; otherwise use blood from PATH.
BLOOD_BIN="${BLOOD_BIN:-${BLOOD_026_BIN:-}}"
if [[ -n "$BLOOD_BIN" && ! -x "$BLOOD_BIN" ]]; then
  resolved="$(command -v "$BLOOD_BIN" 2>/dev/null || true)"
  if [[ -n "$resolved" ]]; then
    BLOOD_BIN="$resolved"
  fi
fi
if [[ -z "$BLOOD_BIN" ]]; then
  if [[ -x /tmp/opencode/bloodtc/.toolchain/0.0.26/blood ]]; then
    BLOOD_BIN=/tmp/opencode/bloodtc/.toolchain/0.0.26/blood
    export BLOOD_STD_STORE="${BLOOD_STD_STORE:-/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store}"
  elif command -v blood >/dev/null 2>&1; then
    BLOOD_BIN="$(command -v blood)"
  elif [[ -x "$HOME/.blood/bin/blood" ]]; then
    BLOOD_BIN="$HOME/.blood/bin/blood"
  fi
fi
if [[ -n "$BLOOD_BIN" ]]; then
  export BLOOD_BIN
fi
if [[ -z "${BLOOD_STD_STORE:-}" && -d /tmp/opencode/bloodtc/.toolchain/0.0.26/std-store ]]; then
  export BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store
fi
if [[ -n "${BLOOD_STD_STORE:-}" ]]; then
  export BLOOD_STD_STORE
fi
export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"
export CC="${CC:-cc}"

HEADER="$ROOT/target/dust_core.h"
LIB="${DUST_BLOOD_CORE_LIB:-$ROOT/target/libdust_blood_core.so}"
ROM="$ROOT/target/roms/homebrew_ds.nds"

section() { printf '\n===== %s =====\n' "$1"; }

FAILURES=0
record() {
  local name="$1" status="$2"
  printf '%-6s %s\n' "$status" "$name"
  [[ "$status" == "FAIL" ]] && FAILURES=$((FAILURES + 1))
  return 0
}

section "Environment"
echo "blood: ${BLOOD_BIN:-<not found>} $([ -n "$BLOOD_BIN" ] && "$BLOOD_BIN" --version 2>&1 | head -n 1 || true)"
echo "BLOOD_TOOLCHAIN: $BLOOD_TOOLCHAIN"
echo "CC: $CC"
if [[ -f "$ROM" ]]; then
  echo "JNI stub ROM: $ROM"
else
  echo "JNI stub ROM: synthetic (target/roms/homebrew_ds.nds absent)"
fi

section "Android JNI host stub"
if [[ "$SKIP_BUILD" -eq 1 && (! -f "$LIB" || ! -f "$HEADER") ]]; then
  echo "error: --skip-build requires existing $LIB and $HEADER" >&2
  record "JNI host stub" FAIL
elif [[ ! -f packages/android_jni/build_test.sh ]]; then
  echo "error: packages/android_jni/build_test.sh missing" >&2
  record "JNI host stub" FAIL
elif bash packages/android_jni/build_test.sh; then
  record "JNI host stub" OK
else
  record "JNI host stub" FAIL
fi

section "C ABI artifacts"
missing=0
for artifact in "$HEADER" "$LIB"; do
  if [[ ! -s "$artifact" ]]; then
    echo "error: missing or empty artifact: $artifact" >&2
    missing=1
  else
    echo "==> $(basename "$artifact"): $(wc -c <"$artifact" | tr -d ' ') bytes"
  fi
done
if [[ "$missing" -eq 0 ]]; then
  record "C ABI artifacts" OK
else
  record "C ABI artifacts" FAIL
fi

section "Android static checks"
if [[ ! -f platform/android/check_static.py ]]; then
  echo "error: platform/android/check_static.py missing" >&2
  record "Android static checks" FAIL
elif ! command -v python3 >/dev/null 2>&1; then
  echo "error: python3 not found" >&2
  record "Android static checks" FAIL
elif python3 platform/android/check_static.py; then
  record "Android static checks" OK
else
  record "Android static checks" FAIL
fi

section "Android APK build script preflight"
BUILD_APK="platform/android/build_apk.sh"
if [[ ! -f "$BUILD_APK" ]]; then
  echo "SKIP   $BUILD_APK not present"
  record "build_apk.sh preflight" SKIP
else
  if bash -n "$BUILD_APK"; then
    record "build_apk.sh syntax" OK
  else
    record "build_apk.sh syntax" FAIL
  fi
  if bash "$BUILD_APK" --help >/dev/null 2>&1; then
    record "build_apk.sh --help" OK
  else
    record "build_apk.sh --help" FAIL
  fi
  check_out=""
  if check_out="$(bash "$BUILD_APK" --check 2>&1)"; then
    echo "$check_out"
    record "build_apk.sh --check" OK
  else
    if grep -qx 'STATUS: MISSING_PREREQUISITES' <<<"$check_out"; then
      echo "$check_out"
      echo "SKIP   build_apk.sh --check: Android SDK/NDK/JDK/Gradle not available (APK build optional/unverified)"
      record "build_apk.sh --check" SKIP
    else
      echo "$check_out" >&2
      record "build_apk.sh --check" FAIL
    fi
  fi
fi

section "Summary"
if [[ "$FAILURES" -eq 0 ]]; then
  record "F4 Android offline verification" OK
  echo
  echo "RESULT: PASS"
  exit 0
fi
echo "==> $FAILURES stage(s) failed"
echo
echo "RESULT: FAIL"
exit 1
