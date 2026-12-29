#!/usr/bin/env bash
# CI supplement: standalone C/package checks, smoke tests, and desktop builds
# that are not covered by `blood test`.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: tools/ci_checks.sh [--help]

Run standalone C/package checks, smoke tests, and desktop builds.
With no arguments, runs every section in order:
  Environment; Shell and Python syntax checks; Homebrew ROMs;
  Build Blood C ABI library; F5 oracle parity;
  desktop_audio/desktop_gamepad/desktop_gpu/desktop_gpu_integration/
  desktop_presence_ipc/android_jni builds and tests;
  Android/web static checks; web server runtime test;
  desktop_gdb/desktop_control builds and smokes;
  desktop_control_cli build and daemon E2E smoke;
  desktop_ui verification, headless benchmark, packaging smoke and
  reproducibility checks.

Options:
  -h, --help  Show this help and exit without side effects.

Environment:
  BLOOD_BIN (or BLOOD_026_BIN)  Blood compiler path.
EOF
}
for arg in "$@"; do
  case "$arg" in
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

section() { printf '\n===== %s =====\n' "$1"; }
skip() { printf 'SKIP: %s\n' "$1"; }

section "Environment"
BLOOD_BIN="${BLOOD_BIN:-${BLOOD_026_BIN:-}}"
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
if [[ -n "$BLOOD_BIN" && ! -x "$BLOOD_BIN" ]]; then
  resolved="$(command -v "$BLOOD_BIN" 2>/dev/null || true)"
  if [[ -n "$resolved" ]]; then
    BLOOD_BIN="$resolved"
  fi
fi
if [[ -z "$BLOOD_BIN" || ! -x "$BLOOD_BIN" ]]; then
  echo "error: Blood compiler not found (set BLOOD_BIN/BLOOD_026_BIN or PATH)" >&2
  exit 1
fi
if [[ -n "${BLOOD_STD_STORE:-}" ]]; then
  export BLOOD_STD_STORE
fi
export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"

# Auto-detect the local Linux Clang 19/wgpu-native wrapper and sysroot when present.
if [[ -z "${BLOOD_CC:-}" && -x /tmp/opencode/llvm/bin/wgpu-clang ]]; then
  export BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
fi
if [[ -z "${CC:-}" && -n "${BLOOD_CC:-}" ]]; then
  export CC="$BLOOD_CC"
fi
if [[ -x /tmp/opencode/llvm/bin/wasm-ld ]]; then
  case ":$PATH:" in
    *":/tmp/opencode/llvm/bin:"*) ;;
    *) export PATH="/tmp/opencode/llvm/bin:$PATH" ;;
  esac
fi
for pc in /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu/pkgconfig /tmp/opencode/sysroot/usr/share/pkgconfig; do
  if [[ -d "$pc" ]]; then
    case ":${PKG_CONFIG_PATH:-}:" in
      *":$pc:"*) ;;
      *) PKG_CONFIG_PATH="$pc${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" ;;
    esac
  fi
done
export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-}"
if [[ -d /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu ]]; then
  export LD_LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
fi
if [[ -z "${WGPU_NATIVE_PREFIX:-}" ]]; then
  for prefix in /tmp/opencode/wgpu-native /usr/local /usr; do
    if [[ -f "$prefix/lib/libwgpu_native.a" && -d "$prefix/include" ]]; then
      export WGPU_NATIVE_PREFIX="$prefix"
      break
    fi
  done
fi

echo "blood: $BLOOD_BIN ($("$BLOOD_BIN" --version 2>&1 | head -n 1))"
echo "BLOOD_TOOLCHAIN: ${BLOOD_TOOLCHAIN}"
echo "BLOOD_CC: ${BLOOD_CC:-<default>}"
echo "CC: ${CC:-<default>}"
echo "WGPU_NATIVE_PREFIX: ${WGPU_NATIVE_PREFIX:-<not found>}"

section "Shell and Python syntax checks"
mapfile -t SYNTAX_SCRIPTS < <(find . -path ./target -prune -o -path ./.git -prune -o -type f -name '*.sh' -print | sort)
if [[ ${#SYNTAX_SCRIPTS[@]} -eq 0 ]]; then
  skip "no shell scripts found"
else
  for script in "${SYNTAX_SCRIPTS[@]}"; do
    bash -n "$script"
  done
  echo "checked ${#SYNTAX_SCRIPTS[@]} shell scripts"
fi

mapfile -t PY_FILES < <(find . -path ./target -prune -o -path ./.git -prune -o -type f -name '*.py' -print | sort)
if [[ ${#PY_FILES[@]} -eq 0 ]]; then
  skip "no python files found"
elif command -v python3 >/dev/null 2>&1; then
  python3 -c '
import ast, pathlib, sys
for path in sys.argv[1:]:
    ast.parse(pathlib.Path(path).read_text(), filename=path)
' "${PY_FILES[@]}"
  echo "checked ${#PY_FILES[@]} python files"
else
  skip "python3 not available"
fi

section "Homebrew ROMs"
ROMS_DIR="$ROOT/target/roms"
REQUIRED_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)
missing_rom=0
for rom in "${REQUIRED_ROMS[@]}"; do
  [[ -f "$ROMS_DIR/$rom" ]] || missing_rom=1
done
if [[ "$missing_rom" -eq 1 ]]; then
  if [[ -f tools/gen_homebrew_roms.py ]] && command -v python3 >/dev/null 2>&1; then
    python3 tools/gen_homebrew_roms.py "$ROMS_DIR"
  else
    skip "cannot generate ROMs (gen_homebrew_roms.py or python3 missing)"
  fi
else
  echo "homebrew ROMs present in $ROMS_DIR"
fi

section "Build Blood C ABI library"
mkdir -p target
"$BLOOD_BIN" build dust_cabi --release --emit cdylib \
  --emit-header target/dust_core.h \
  -o target/libdust_blood_core.so
if [[ -f packages/cabi/test_cabi.c ]]; then
  if command -v cc >/dev/null 2>&1; then
    cc -O2 -Itarget packages/cabi/test_cabi.c \
      -Ltarget -ldust_blood_core -Wl,-rpath,'$ORIGIN' \
      -o target/test_cabi
    ./target/test_cabi
  else
    skip "cc not available for test_cabi"
  fi
else
  skip "packages/cabi/test_cabi.c missing"
fi

section "F5 oracle parity (Blood bench, frozen Rust golden)"
if [[ ! -f tools/verify_oracle.sh ]]; then
  skip "tools/verify_oracle.sh missing"
else
  # Normal verification never invokes Rust; verify_oracle.sh builds target/dust-blood-bench
  # itself when absent or stale. Point the Rust binary at a nonexistent path to prove it.
  DUST_RUST_BENCH_BIN=/nonexistent/dust-rust-bench \
    BLOOD_026_BIN="$BLOOD_BIN" \
    bash tools/verify_oracle.sh --json
fi

section "desktop_audio C build and null-PCM test"
if [[ -f packages/desktop_audio/build.sh ]]; then
  bash packages/desktop_audio/build.sh
else
  skip "packages/desktop_audio/build.sh missing"
fi

section "desktop_gamepad C build and test"
if [[ -f packages/desktop_gamepad/build.sh ]]; then
  bash packages/desktop_gamepad/build.sh
else
  skip "packages/desktop_gamepad/build.sh missing"
fi

section "desktop_gpu C build and headless wgpu-native test"
if [[ ! -f packages/desktop_gpu/build.sh ]]; then
  skip "packages/desktop_gpu/build.sh missing"
elif [[ -z "${WGPU_NATIVE_PREFIX:-}" || ! -f "$WGPU_NATIVE_PREFIX/lib/libwgpu_native.a" || ! -d "$WGPU_NATIVE_PREFIX/include" ]]; then
  skip "wgpu-native static lib/headers not found (set WGPU_NATIVE_PREFIX)"
else
  echo "using WGPU_NATIVE_PREFIX=$WGPU_NATIVE_PREFIX"
  bash packages/desktop_gpu/build.sh
fi

section "desktop_gpu_integration build and test"
if [[ ! -f packages/desktop_gpu_integration/build.sh ]]; then
  skip "packages/desktop_gpu_integration/build.sh not present"
elif [[ -z "${WGPU_NATIVE_PREFIX:-}" || ! -f "$WGPU_NATIVE_PREFIX/lib/libwgpu_native.a" || ! -d "$WGPU_NATIVE_PREFIX/include" ]]; then
  skip "wgpu-native static lib/headers not found (set WGPU_NATIVE_PREFIX)"
else
  echo "using WGPU_NATIVE_PREFIX=$WGPU_NATIVE_PREFIX"
  bash packages/desktop_gpu_integration/build.sh
fi

section "desktop_presence_ipc C build and test"
if [[ -f packages/desktop_presence_ipc/build.sh ]]; then
  bash packages/desktop_presence_ipc/build.sh
else
  skip "packages/desktop_presence_ipc/build.sh missing"
fi

section "android_jni C/JNI stub test"
if [[ -f packages/android_jni/build_test.sh ]]; then
  bash packages/android_jni/build_test.sh
else
  skip "packages/android_jni/build_test.sh missing"
fi

section "android host static checks (F4)"
if [[ ! -f platform/android/check_static.py ]]; then
  skip "platform/android/check_static.py missing"
elif ! command -v python3 >/dev/null 2>&1; then
  skip "python3 not available for Android static checks"
else
  python3 platform/android/check_static.py
fi

section "web host static checks (F4)"
if [[ ! -f packages/wasm/web/check_static.py ]]; then
  skip "packages/wasm/web/check_static.py missing"
elif ! command -v python3 >/dev/null 2>&1; then
  skip "python3 not available for web static checks"
else
  python3 packages/wasm/web/check_static.py
fi

section "web server runtime test"
if [[ ! -f packages/wasm/web/tests/test_server.py ]]; then
  skip "packages/wasm/web/tests/test_server.py missing"
elif ! command -v python3 >/dev/null 2>&1; then
  skip "python3 not available for web server runtime test"
else
  python3 packages/wasm/web/tests/test_server.py
fi

section "desktop_gdb build and RSP smoke"
if [[ -f packages/desktop_gdb/package.blood && -f packages/desktop_gdb/tests/smoke.py ]]; then
  "$BLOOD_BIN" build dust_desktop_gdb.main --release -o target/dust-desktop-gdb
  if [[ -f "$ROMS_DIR/homebrew_ds.nds" ]]; then
    if command -v python3 >/dev/null 2>&1; then
      python3 packages/desktop_gdb/tests/smoke.py \
        target/dust-desktop-gdb "$ROMS_DIR/homebrew_ds.nds"
    else
      skip "python3 not available for desktop_gdb smoke"
    fi
  else
    skip "target/roms/homebrew_ds.nds missing"
  fi
else
  skip "desktop_gdb package or smoke.py missing"
fi

section "desktop_control build and smoke"
if [[ -f packages/desktop_control/package.blood && -f packages/desktop_control/tests/smoke.py ]]; then
  "$BLOOD_BIN" build dust_desktop_control.main --release \
    -o target/dust_desktop_control
  if [[ -f "$ROMS_DIR/homebrew_ds.nds" ]]; then
    if command -v python3 >/dev/null 2>&1; then
      python3 packages/desktop_control/tests/smoke.py \
        target/dust_desktop_control "$ROMS_DIR/homebrew_ds.nds"
    else
      skip "python3 not available for desktop_control smoke"
    fi
  else
    skip "target/roms/homebrew_ds.nds missing"
  fi
else
  skip "desktop_control package or smoke.py missing"
fi

section "desktop_control_cli build and daemon E2E smoke"
if [[ -f packages/desktop_control_cli/package.blood && -f packages/desktop_control_cli/tests/smoke.py ]]; then
  if [[ ! -x target/dust_desktop_control && -f packages/desktop_control/package.blood ]]; then
    "$BLOOD_BIN" build dust_desktop_control.main --release \
      -o target/dust_desktop_control
  fi
  if [[ ! -x target/dust_desktop_control ]]; then
    skip "target/dust_desktop_control not built and desktop_control package missing"
  else
    "$BLOOD_BIN" build dust_desktop_control_cli.main --release \
      -o target/dust_desktop_control_cli
    if [[ -f "$ROMS_DIR/homebrew_ds.nds" ]]; then
      if command -v python3 >/dev/null 2>&1; then
        python3 packages/desktop_control_cli/tests/smoke.py \
          target/dust_desktop_control_cli target/dust_desktop_control \
          "$ROMS_DIR/homebrew_ds.nds"
      else
        skip "python3 not available for desktop_control_cli smoke"
      fi
    else
      skip "target/roms/homebrew_ds.nds missing"
    fi
  fi
else
  skip "desktop_control_cli package or smoke.py missing"
fi

section "desktop_ui homebrew ROM verification"
if [[ ! -f tools/verify_desktop_ui.sh ]]; then
  skip "tools/verify_desktop_ui.sh missing"
elif [[ -x target/dust-desktop-ui ]]; then
  BLOOD_026_BIN="$BLOOD_BIN" bash tools/verify_desktop_ui.sh --skip-build
else
  BLOOD_026_BIN="$BLOOD_BIN" bash tools/verify_desktop_ui.sh
fi

section "desktop_ui headless benchmark"
if [[ ! -f tools/bench_desktop_ui.sh ]]; then
  skip "tools/bench_desktop_ui.sh missing"
elif [[ ! -x target/dust-desktop-ui ]]; then
  skip "target/dust-desktop-ui not built"
else
  BLOOD_026_BIN="$BLOOD_BIN" bash tools/bench_desktop_ui.sh \
    --headless --frames 30 --skip-build
fi

section "packaging static validation"
if [[ ! -f platform/check_packaging_static.py ]]; then
  skip "platform/check_packaging_static.py missing"
elif ! command -v python3 >/dev/null 2>&1; then
  skip "python3 not available for packaging static validation"
else
  python3 platform/check_packaging_static.py
fi

section "desktop_ui packaging smoke"
if [[ ! -f tools/package_desktop_ui.sh ]]; then
  skip "tools/package_desktop_ui.sh missing"
elif [[ ! -x target/dust-desktop-ui ]]; then
  skip "target/dust-desktop-ui not built"
elif [[ ! -f "$ROMS_DIR/homebrew_ds_3d.nds" ]]; then
  skip "target/roms/homebrew_ds_3d.nds missing"
else
  DIST_CI="$ROOT/target/dist-ci"
  trap 'rm -rf "$ROOT/target/dist-ci"' EXIT
  rm -rf "$DIST_CI"
  bash tools/package_desktop_ui.sh --no-build --version 0.0.0-ci --out-dir target/dist-ci

  DIST_NAME="dust-blood-ui-0.0.0-ci-linux-x86_64"
  TARBALL="$DIST_CI/$DIST_NAME.tar.gz"
  if [[ ! -f "$TARBALL" ]]; then
    echo "error: packaged tarball missing: $TARBALL" >&2
    exit 1
  fi
  CONTENTS="$(tar -tzf "$TARBALL")"
  for required in \
    "$DIST_NAME/bin/dust-desktop-ui" \
    "$DIST_NAME/share/applications/dust-blood-ui.desktop" \
    "$DIST_NAME/share/icons/hicolor/scalable/apps/dust-blood-ui.svg" \
    "$DIST_NAME/share/doc/dust-blood-ui/README.md" \
    "$DIST_NAME/share/doc/dust-blood-ui/LICENSE" \
    "$DIST_NAME/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md" \
    "$DIST_NAME/install.sh"; do
    if ! grep -qx "$required" <<<"$CONTENTS"; then
      echo "error: packaged tarball missing $required" >&2
      exit 1
    fi
  done

  EXTRACT_DIR="$DIST_CI/extract"
  mkdir -p "$EXTRACT_DIR"
  tar -xzf "$TARBALL" -C "$EXTRACT_DIR"
  pkg_bin="$EXTRACT_DIR/$DIST_NAME/bin/dust-desktop-ui"
  if [[ ! -x "$pkg_bin" ]]; then
    echo "error: extracted binary missing or not executable: $pkg_bin" >&2
    exit 1
  fi
  OUT="$(
    LD_LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
      "$pkg_bin" --rom "$ROMS_DIR/homebrew_ds_3d.nds" --headless-frames 30 2>&1
  )"
  echo "$OUT"
  if ! grep -q 'fb_hash=0xbc52c854787b4034' <<<"$OUT"; then
    echo "error: packaged binary fb_hash mismatch (expected 0xbc52c854787b4034)" >&2
    exit 1
  fi
  rm -rf "$DIST_CI"
  trap - EXIT
fi

section "packaging reproducibility"
if [[ ! -f tools/verify_packaging_repro.sh ]]; then
  skip "tools/verify_packaging_repro.sh missing"
elif [[ ! -x target/dust-desktop-ui ]]; then
  skip "target/dust-desktop-ui not built"
elif [[ ! -f platform/check_packaging_static.py ]]; then
  skip "platform/check_packaging_static.py missing"
else
  bash tools/verify_packaging_repro.sh
fi

printf '\n===== Result =====\n'
echo "ci_checks: OK"
