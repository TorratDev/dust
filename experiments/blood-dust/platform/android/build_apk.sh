#!/usr/bin/env bash
# Build the Dust Blood arm64 debug APK: stage libdust_blood_core.so (Blood
# dust_cabi) + libdust_jni.so (NDK clang) into jniLibs, then run Gradle.
set -euo pipefail

MODE="build"
MODE_EXPLICIT=""
OUT_DIR=""

usage() {
  cat <<'EOF'
Usage: platform/android/build_apk.sh [options]

Options:
  --check              Offline, read-only prerequisite validation only (no
                       build, no files written). Runs blood --version, javac
                       -version and gradle --version and checks versions:
                       Blood 0.0.26 (workspace pin), JDK 17+, Gradle 8.9+
                       (AGP 8.7.3 minimum), NDK API 28, Android SDK platform
                       android-35 + build-tools 35.0.0 (aapt2). Exits 0 only
                       when READY, 1 on missing or mismatched prerequisites.
  --build              Build the debug APK (default). Gradle may need network
                       access (or a warm cache) to resolve plugins/deps.
  --out-dir <dir>      After a successful build, copy app-debug.apk to <dir>.
  -h, --help           Show this help.

Environment:
  BLOOD_BIN            Optional path to the Blood 0.0.26 CLI (default:
                       $HOME/.blood/bin/blood or PATH). The workspace pin is
                       enforced; BLOOD_TOOLCHAIN=local does not bypass it.
  ANDROID_NDK_HOME, NDK_HOME
                       Android NDK root (fallback: $ANDROID_SDK_ROOT/ndk/<latest>
                       or $ANDROID_HOME/ndk/<latest>).
  JAVA_HOME            JDK 17+ root with bin/java and bin/javac.
  GRADLE_BIN           Optional path to Gradle 8.9+ (default: gradle on PATH).
  ANDROID_SDK_ROOT, ANDROID_HOME
                       Android SDK root with platforms/android-35/android.jar
                       and build-tools/35.0.0/aapt2.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --check)
      if [[ -n "$MODE_EXPLICIT" && "$MODE_EXPLICIT" != "check" ]]; then
        echo "error: --check and --build cannot be combined" >&2
        exit 2
      fi
      MODE_EXPLICIT="check"
      MODE="check"
      shift
      ;;
    --build)
      if [[ -n "$MODE_EXPLICIT" && "$MODE_EXPLICIT" != "build" ]]; then
        echo "error: --check and --build cannot be combined" >&2
        exit 2
      fi
      MODE_EXPLICIT="build"
      MODE="build"
      shift
      ;;
    --out-dir)
      if [[ $# -lt 2 || -z "$2" || "$2" == -* ]]; then
        echo "error: --out-dir requires a non-empty directory path (got '${2:-<none>}')" >&2
        exit 2
      fi
      OUT_DIR="$2"
      shift 2
      ;;
    --out-dir=*)
      OUT_DIR="${1#*=}"
      if [[ -z "$OUT_DIR" || "$OUT_DIR" == -* ]]; then
        echo "error: --out-dir requires a non-empty directory path (got '${OUT_DIR}')" >&2
        exit 2
      fi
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

if [[ -n "$OUT_DIR" && -z "${OUT_DIR//[[:space:]]/}" ]]; then
  echo "error: --out-dir must not be empty" >&2
  exit 2
fi

SCRIPT_DIR="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
ANDROID_DIR="$SCRIPT_DIR"
BLOOD_WORKSPACE="$(cd -P -- "${ANDROID_DIR}/../.." && pwd -P)"
JNI_DIR="${ANDROID_DIR}/app/src/main/jniLibs/arm64-v8a"
CORE_SO="${JNI_DIR}/libdust_blood_core.so"
JNI_SO="${JNI_DIR}/libdust_jni.so"
CABI_MANIFEST="${BLOOD_WORKSPACE}/packages/cabi/package.blood"
JNI_C="${BLOOD_WORKSPACE}/packages/android_jni/c/dust_jni.c"
JNI_H="${BLOOD_WORKSPACE}/packages/android_jni/c/dust_jni.h"
CORE_HEADER="${BLOOD_WORKSPACE}/target/dust_core.h"
BUILT_APK="${ANDROID_DIR}/app/build/outputs/apk/debug/app-debug.apk"

API_LEVEL=28
ABI="arm64-v8a"
BLOOD_VERSION=""
REQUIRED_BLOOD_VERSION="0.0.26"
REQUIRED_GRADLE_VERSION="8.9"
JDK_VERSION=""
GRADLE_VERSION=""
HOST_TAG=""
LLVM_DIR=""
CLANG_BIN=""
LD_LLD=""
SYSROOT_INCLUDE=""
CRTBEGIN_SO=""
NDK_ROOT=""
NDK_SOURCE=""
SDK_ROOT=""
SDK_SOURCE=""
AAPT2_BIN=""
JDK_HOME=""
JAVA_BIN=""
JAVAC_BIN=""
MISSING=()
MISSING_COUNT=0

add_missing() {
  MISSING[${MISSING_COUNT}]="$1"
  MISSING_COUNT=$((MISSING_COUNT + 1))
}

detect_host_tag() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Linux)
      if [[ "$arch" == "x86_64" || "$arch" == "amd64" ]]; then
        echo "linux-x86_64"
      fi
      ;;
    Darwin)
      if [[ "$arch" == "arm64" || "$arch" == "aarch64" ]]; then
        echo "darwin-arm64"
      elif [[ "$arch" == "x86_64" ]]; then
        echo "darwin-x86_64"
      fi
      ;;
  esac
}

abs_path() {
  local p="$1"
  if [[ "$p" == /* ]]; then
    printf '%s\n' "$p"
  else
    printf '%s/%s\n' "$(pwd)" "$p"
  fi
}

resolve_symlink() {
  local p="$1" target i=0
  while [[ -L "$p" && $i -lt 40 ]]; do
    target="$(readlink "$p")" || break
    if [[ "$target" == /* ]]; then
      p="$target"
    else
      p="$(dirname -- "$p")/${target}"
    fi
    i=$((i + 1))
  done
  printf '%s\n' "$p"
}

jdk_root_valid() {
  local root="$1"
  [[ -n "$root" && "$root" != "/" && "$root" != "/usr" && \
     -f "${root}/release" && \
     -f "${root}/bin/java" && -x "${root}/bin/java" && \
     -f "${root}/bin/javac" && -x "${root}/bin/javac" ]]
}

HOST_TAG="$(detect_host_tag)"
if [[ -z "$HOST_TAG" ]]; then
  add_missing "Unsupported host: $(uname -s) $(uname -m) (supported: Linux x86_64, macOS arm64/x86_64; Windows is not supported)"
fi

# Repository inputs (read-only).
[[ -f "${BLOOD_WORKSPACE}/workspace.blood" ]] || \
  add_missing "Blood workspace missing: ${BLOOD_WORKSPACE}/workspace.blood"
if [[ ! -f "$CABI_MANIFEST" ]]; then
  add_missing "dust_cabi manifest missing: ${CABI_MANIFEST}"
elif ! grep -Eq 'name:[[:space:]]*"dust_cabi"' "$CABI_MANIFEST"; then
  add_missing "dust_cabi package not declared in: ${CABI_MANIFEST}"
fi
[[ -f "$JNI_C" ]] || add_missing "JNI source missing: ${JNI_C}"
[[ -f "$JNI_H" ]] || add_missing "JNI header missing: ${JNI_H}"
for f in "${ANDROID_DIR}/settings.gradle.kts" "${ANDROID_DIR}/build.gradle.kts" \
         "${ANDROID_DIR}/app/build.gradle.kts"; do
  [[ -f "$f" ]] || add_missing "Gradle project file missing: ${f}"
done

# Blood CLI: BLOOD_BIN, $HOME/.blood/bin, then PATH.
BLOOD_BIN="${BLOOD_BIN:-}"
if [[ -n "$BLOOD_BIN" ]]; then
  if [[ ! -f "$BLOOD_BIN" || ! -x "$BLOOD_BIN" ]]; then
    resolved="$(command -v -- "$BLOOD_BIN" 2>/dev/null || true)"
    if [[ -n "$resolved" && -f "$resolved" && -x "$resolved" ]]; then
      BLOOD_BIN="$(abs_path "$resolved")"
    else
      add_missing "Blood CLI missing or not executable: ${BLOOD_BIN} (from BLOOD_BIN)"
      BLOOD_BIN=""
    fi
  else
    BLOOD_BIN="$(abs_path "$BLOOD_BIN")"
  fi
elif [[ -f "${HOME}/.blood/bin/blood" && -x "${HOME}/.blood/bin/blood" ]]; then
  BLOOD_BIN="$(abs_path "${HOME}/.blood/bin/blood")"
else
  resolved="$(command -v blood 2>/dev/null || true)"
  if [[ -n "$resolved" && -f "$resolved" && -x "$resolved" ]]; then
    BLOOD_BIN="$(abs_path "$resolved")"
  else
    add_missing "Blood CLI not found: set BLOOD_BIN or install \$HOME/.blood/bin/blood on PATH (requires ${REQUIRED_BLOOD_VERSION})"
  fi
fi

# Validate the Blood version against the workspace pin (0.0.26), including
# when BLOOD_TOOLCHAIN=local is used. Require a full release-token boundary
# so prerelease/suffix versions (e.g. 0.0.26-rc1, 0.0.26.1) are rejected.
if [[ -n "$BLOOD_BIN" ]]; then
  if ! blood_version_out="$("$BLOOD_BIN" --version 2>&1)"; then
    add_missing "Blood CLI version check failed: ${BLOOD_BIN} --version did not succeed"
  elif [[ "$blood_version_out" =~ (^|[[:space:]])blood[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+)([[:space:]]|$) ]]; then
    BLOOD_VERSION="${BASH_REMATCH[2]}"
    if [[ "$BLOOD_VERSION" != "$REQUIRED_BLOOD_VERSION" ]]; then
      add_missing "Blood CLI version ${BLOOD_VERSION} != required ${REQUIRED_BLOOD_VERSION} (workspace pin; BLOOD_TOOLCHAIN=${BLOOD_TOOLCHAIN:-local} cannot bypass this)"
    fi
  else
    add_missing "Blood CLI version could not be parsed from '${BLOOD_BIN} --version' (requires exact release ${REQUIRED_BLOOD_VERSION}; prerelease/suffix rejected)"
  fi
fi

# Android SDK root (read-only).
if [[ -n "${ANDROID_SDK_ROOT:-}" ]]; then
  SDK_ROOT="$ANDROID_SDK_ROOT"
  SDK_SOURCE="ANDROID_SDK_ROOT"
elif [[ -n "${ANDROID_HOME:-}" ]]; then
  SDK_ROOT="$ANDROID_HOME"
  SDK_SOURCE="ANDROID_HOME"
fi
if [[ -z "$SDK_ROOT" ]]; then
  add_missing "Android SDK: ANDROID_SDK_ROOT/ANDROID_HOME not set; expected <sdk>/platforms/android-35/android.jar and <sdk>/build-tools/35.0.0/aapt2"
elif [[ ! -d "$SDK_ROOT" ]]; then
  add_missing "Android SDK root directory missing: ${SDK_ROOT} (via ${SDK_SOURCE})"
else
  SDK_ROOT="$(cd -P -- "$SDK_ROOT" && pwd -P)"
  [[ -f "${SDK_ROOT}/platforms/android-35/android.jar" ]] || \
    add_missing "Android SDK platform missing: ${SDK_ROOT}/platforms/android-35/android.jar"
  AAPT2_BIN="${SDK_ROOT}/build-tools/35.0.0/aapt2"
  if [[ ! -f "$AAPT2_BIN" || ! -x "$AAPT2_BIN" ]]; then
    add_missing "Android SDK build-tools 35.0.0 aapt2 missing or not executable: ${AAPT2_BIN}"
    AAPT2_BIN=""
  fi
fi

# Android NDK: same resolution/checks as the legacy Android host script build_blood_android.sh (frozen).
if [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
  NDK_ROOT="$ANDROID_NDK_HOME"
  NDK_SOURCE="ANDROID_NDK_HOME"
elif [[ -n "${NDK_HOME:-}" ]]; then
  NDK_ROOT="$NDK_HOME"
  NDK_SOURCE="NDK_HOME"
elif [[ -n "$SDK_ROOT" && -d "${SDK_ROOT}/ndk" ]]; then
  latest_ndk="$(ls -1 "${SDK_ROOT}/ndk" 2>/dev/null | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1 || true)"
  if [[ -n "$latest_ndk" ]]; then
    NDK_ROOT="${SDK_ROOT}/ndk/${latest_ndk}"
    NDK_SOURCE="${SDK_SOURCE}/ndk"
  fi
fi
if [[ -z "$HOST_TAG" ]]; then
  : # unsupported host already reported above
elif [[ -z "$NDK_ROOT" ]]; then
  add_missing "Android NDK not found: set ANDROID_NDK_HOME (or NDK_HOME) to the NDK root (fallback <sdk>/ndk/<latest>); expected toolchains/llvm/prebuilt/${HOST_TAG}/bin/aarch64-linux-android${API_LEVEL}-clang"
elif [[ ! -d "$NDK_ROOT" ]]; then
  add_missing "Android NDK root directory missing: ${NDK_ROOT} (via ${NDK_SOURCE})"
else
  NDK_ROOT="$(cd -P -- "$NDK_ROOT" && pwd -P)"
  LLVM_DIR="${NDK_ROOT}/toolchains/llvm/prebuilt/${HOST_TAG}"
  if [[ ! -d "$LLVM_DIR" && "$HOST_TAG" == "darwin-arm64" && \
        -d "${NDK_ROOT}/toolchains/llvm/prebuilt/darwin-x86_64" ]]; then
    LLVM_DIR="${NDK_ROOT}/toolchains/llvm/prebuilt/darwin-x86_64"
  fi
  if [[ ! -d "$LLVM_DIR" ]]; then
    add_missing "Android NDK LLVM prebuilt directory missing: ${LLVM_DIR} (required: bin/aarch64-linux-android${API_LEVEL}-clang, bin/ld.lld, sysroot/usr/include, sysroot/usr/lib/aarch64-linux-android/${API_LEVEL}/crtbegin_so.o)"
  else
    CLANG_BIN="${LLVM_DIR}/bin/aarch64-linux-android${API_LEVEL}-clang"
    LD_LLD="${LLVM_DIR}/bin/ld.lld"
    SYSROOT_INCLUDE="${LLVM_DIR}/sysroot/usr/include"
    CRTBEGIN_SO="${LLVM_DIR}/sysroot/usr/lib/aarch64-linux-android/${API_LEVEL}/crtbegin_so.o"
    [[ -f "$CLANG_BIN" && -x "$CLANG_BIN" ]] || add_missing "NDK clang wrapper missing or not executable: ${CLANG_BIN}"
    [[ -f "$LD_LLD" && -x "$LD_LLD" ]] || add_missing "NDK ld.lld missing or not executable: ${LD_LLD}"
    [[ -d "$SYSROOT_INCLUDE" ]] || add_missing "NDK sysroot headers missing: ${SYSROOT_INCLUDE}"
    [[ -f "$CRTBEGIN_SO" ]] || add_missing "NDK API ${API_LEVEL} crtbegin_so.o missing: ${CRTBEGIN_SO}"
  fi
fi

# JDK 17+ (canonicalized JAVA_HOME, macOS java_home, or derived from the real
# javac path with JDK root markers; never treat /usr as a JDK root stub).
jdk_from_java_home=""
if [[ "$(uname -s)" == "Darwin" && -x /usr/libexec/java_home ]]; then
  jdk_from_java_home="$(/usr/libexec/java_home -v 17+ 2>/dev/null || true)"
fi
if [[ -n "${JAVA_HOME:-}" ]]; then
  if [[ ! -d "$JAVA_HOME" ]]; then
    add_missing "JDK: JAVA_HOME directory missing: ${JAVA_HOME}"
  else
    JDK_HOME="$(cd -P -- "$JAVA_HOME" && pwd -P)"
    JAVA_BIN="${JDK_HOME}/bin/java"
    JAVAC_BIN="${JDK_HOME}/bin/javac"
    [[ -f "$JAVA_BIN" && -x "$JAVA_BIN" ]] || add_missing "JDK: java missing or not executable: ${JAVA_BIN} (JAVA_HOME=${JDK_HOME})"
    [[ -f "$JAVAC_BIN" && -x "$JAVAC_BIN" ]] || add_missing "JDK: javac missing or not executable: ${JAVAC_BIN} (JAVA_HOME=${JDK_HOME})"
  fi
elif [[ -n "$jdk_from_java_home" ]]; then
  jdk_candidate="$(cd -P -- "$jdk_from_java_home" 2>/dev/null && pwd -P || true)"
  if jdk_root_valid "$jdk_candidate"; then
    JDK_HOME="$jdk_candidate"
    JAVA_BIN="${JDK_HOME}/bin/java"
    JAVAC_BIN="${JDK_HOME}/bin/javac"
  else
    add_missing "JDK: /usr/libexec/java_home -v 17+ returned invalid JDK root: ${jdk_from_java_home} (requires release, bin/java, bin/javac)"
  fi
elif command -v javac >/dev/null 2>&1; then
  javac_path="$(command -v javac)"
  if [[ ! -f "$javac_path" || ! -x "$javac_path" ]]; then
    add_missing "JDK: javac on PATH is missing or not executable: ${javac_path}"
  else
    javac_path="$(abs_path "$javac_path")"
    javac_real="$(resolve_symlink "$javac_path")"
    javac_dir="$(cd -P -- "$(dirname -- "$javac_real")" 2>/dev/null && pwd -P || true)"
    jdk_candidate=""
    if [[ -n "$javac_dir" ]]; then
      jdk_candidate="$(cd -P -- "$(dirname -- "$javac_dir")" 2>/dev/null && pwd -P || true)"
    fi
    if [[ "$jdk_candidate" == "/usr" ]]; then
      add_missing "JDK: refusing /usr as JDK root (macOS /usr/bin/javac is a stub); set JAVA_HOME to a JDK 17+"
    elif jdk_root_valid "$jdk_candidate"; then
      JDK_HOME="$jdk_candidate"
      JAVA_BIN="${JDK_HOME}/bin/java"
      JAVAC_BIN="${JDK_HOME}/bin/javac"
    else
      add_missing "JDK: cannot derive JDK root from javac: ${javac_path} -> ${javac_real} (requires release, bin/java, bin/javac); set JAVA_HOME to a JDK 17+"
    fi
  fi
else
  add_missing "JDK: JAVA_HOME is not set and javac not found on PATH; set JAVA_HOME to a JDK 17+ (expected \$JAVA_HOME/bin/java and \$JAVA_HOME/bin/javac)"
fi

if [[ -n "$JAVAC_BIN" && -f "$JAVAC_BIN" && -x "$JAVAC_BIN" ]]; then
  if ! javac_version_out="$("$JAVAC_BIN" -version 2>&1)"; then
    add_missing "JDK: ${JAVAC_BIN} -version failed"
  elif [[ "$javac_version_out" =~ (^|[[:space:]])javac[[:space:]]+([0-9]+)(\.([0-9]+))?(\.([0-9]+))?([[:space:]]|$) ]]; then
    jdk_major="${BASH_REMATCH[2]}"
    jdk_minor="${BASH_REMATCH[4]:-0}"
    if [[ "$jdk_major" == "1" ]]; then
      jdk_major="$jdk_minor"
    fi
    JDK_VERSION="${BASH_REMATCH[2]}${BASH_REMATCH[3]:-}${BASH_REMATCH[5]:-}"
    if (( 10#$jdk_major < 17 )); then
      add_missing "JDK version ${JDK_VERSION} < required 17 (${JAVAC_BIN} -version)"
    fi
  else
    add_missing "JDK version could not be parsed from '${JAVAC_BIN} -version' (requires release numeric version 17+; prerelease/suffix rejected)"
  fi
fi

# Gradle >= 8.9 (AGP 8.7.3 minimum; no wrapper is committed).
GRADLE_BIN="${GRADLE_BIN:-}"
if [[ -n "$GRADLE_BIN" ]]; then
  if [[ ! -f "$GRADLE_BIN" || ! -x "$GRADLE_BIN" ]]; then
    resolved="$(command -v -- "$GRADLE_BIN" 2>/dev/null || true)"
    if [[ -n "$resolved" && -f "$resolved" && -x "$resolved" ]]; then
      GRADLE_BIN="$(abs_path "$resolved")"
    else
      add_missing "Gradle missing or not executable: ${GRADLE_BIN} (from GRADLE_BIN)"
      GRADLE_BIN=""
    fi
  else
    GRADLE_BIN="$(abs_path "$GRADLE_BIN")"
  fi
else
  resolved="$(command -v gradle 2>/dev/null || true)"
  if [[ -n "$resolved" && -f "$resolved" && -x "$resolved" ]]; then
    GRADLE_BIN="$(abs_path "$resolved")"
  else
    add_missing "Gradle not found: install Gradle ${REQUIRED_GRADLE_VERSION}+ on PATH or set GRADLE_BIN=/path/to/gradle (no gradlew wrapper is committed)"
  fi
fi

if [[ -n "$GRADLE_BIN" ]]; then
  if ! gradle_version_out="$(JAVA_HOME="$JDK_HOME" PATH="${JDK_HOME:+${JDK_HOME}/bin:}${PATH}" "$GRADLE_BIN" --version 2>&1)"; then
    add_missing "Gradle version check failed: ${GRADLE_BIN} --version did not succeed"
  elif [[ "$gradle_version_out" =~ (^|[[:space:]])Gradle[[:space:]]+([0-9]+)\.([0-9]+)(\.[0-9]+)?([[:space:]]|$) ]]; then
    gradle_major="${BASH_REMATCH[2]}"
    gradle_minor="${BASH_REMATCH[3]}"
    GRADLE_VERSION="${gradle_major}.${gradle_minor}${BASH_REMATCH[4]:-}"
    if (( 10#$gradle_major < 8 || (10#$gradle_major == 8 && 10#$gradle_minor < 9) )); then
      add_missing "Gradle version ${GRADLE_VERSION} < required ${REQUIRED_GRADLE_VERSION} (AGP 8.7.3 requires Gradle ${REQUIRED_GRADLE_VERSION}+)"
    fi
  else
    add_missing "Gradle version could not be parsed from '${GRADLE_BIN} --version' (requires release numeric version ${REQUIRED_GRADLE_VERSION}+; prerelease/suffix rejected)"
  fi
fi

echo "=== Dust Blood Android APK plan ==="
echo "mode:         ${MODE}"
echo "workspace:    ${BLOOD_WORKSPACE}"
echo "blood:        ${BLOOD_BIN:-<not found>} (version=${BLOOD_VERSION:-<unknown>}, required=${REQUIRED_BLOOD_VERSION})"
echo "ndk root:     ${NDK_ROOT:-<not found>}${NDK_SOURCE:+ (via ${NDK_SOURCE})}"
echo "clang:        ${CLANG_BIN:-<not found>}"
echo "sdk root:     ${SDK_ROOT:-<not found>}${SDK_SOURCE:+ (via ${SDK_SOURCE})}"
echo "aapt2:        ${AAPT2_BIN:-<not found>}"
echo "jdk:          ${JDK_HOME:-<not found>} (version=${JDK_VERSION:-<unknown>}, required>=17, java=${JAVA_BIN:-<not found>}, javac=${JAVAC_BIN:-<not found>})"
echo "gradle:       ${GRADLE_BIN:-<not found>} (version=${GRADLE_VERSION:-<unknown>}, required>=${REQUIRED_GRADLE_VERSION})"
echo "core lib:     ${CORE_SO}"
echo "jni lib:      ${JNI_SO}"
echo "apk output:   ${BUILT_APK}"

if [[ "$MISSING_COUNT" -ne 0 ]]; then
  echo
  echo "missing prerequisites:"
  for item in "${MISSING[@]}"; do
    printf '  - %s\n' "$item"
  done
  echo "STATUS: MISSING_PREREQUISITES"
  exit 1
fi

if [[ "$MODE" == "check" ]]; then
  echo "STATUS: READY"
  exit 0
fi

# Preflight passed; only now create build outputs.
mkdir -p "${BLOOD_WORKSPACE}/target" "$JNI_DIR"

echo
echo "==> [1/3] blood build dust_cabi (${ABI}, API ${API_LEVEL}, --target android-arm64)"
(
  cd -- "$BLOOD_WORKSPACE"
  ANDROID_NDK_HOME="$NDK_ROOT" \
  BLOOD_CC="$CLANG_BIN" \
  BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}" \
  "$BLOOD_BIN" build dust_cabi --release --opt 3 --lto full --emit cdylib \
    --emit-header "$CORE_HEADER" --target android-arm64 -o "$CORE_SO"
)

echo
echo "==> [2/3] compile libdust_jni.so with NDK clang"
"$CLANG_BIN" \
  -std=c11 -O2 -fPIC -shared -Wall -Wextra -Werror \
  -I "$(dirname -- "$CORE_HEADER")" -I "${BLOOD_WORKSPACE}/packages/android_jni/c" \
  "$JNI_C" \
  -L "$JNI_DIR" -Wl,-soname,libdust_jni.so \
  -Wl,--no-undefined -Wl,-z,max-page-size=16384 \
  -ldust_blood_core -o "$JNI_SO"

echo
echo "==> [3/3] gradle :app:assembleDebug"
(
  cd -- "$ANDROID_DIR"
  JAVA_HOME="$JDK_HOME" \
  PATH="${JDK_HOME}/bin:${PATH}" \
  ANDROID_HOME="$SDK_ROOT" \
  ANDROID_SDK_ROOT="$SDK_ROOT" \
  ANDROID_NDK_HOME="$NDK_ROOT" \
  "$GRADLE_BIN" :app:assembleDebug
)

[[ -s "$BUILT_APK" ]] || {
  echo "error: Gradle completed but APK is missing or empty: ${BUILT_APK}" >&2
  exit 1
}

if [[ -n "$OUT_DIR" ]]; then
  OUT_DIR="$(abs_path "$OUT_DIR")"
  mkdir -p "$OUT_DIR"
  cp -- "$BUILT_APK" "${OUT_DIR}/app-debug.apk"
  echo "apk: ${OUT_DIR}/app-debug.apk"
else
  echo "apk: ${BUILT_APK}"
fi
echo "STATUS: BUILT"
