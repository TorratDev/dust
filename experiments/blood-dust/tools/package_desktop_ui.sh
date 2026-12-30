#!/usr/bin/env bash
# Assemble a redistributable Linux x86_64 package for the Blood desktop UI.
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$ROOT/../.." && pwd)"

SKIP_BUILD=0
VERSION=""
OUT_DIR=""

usage() {
  cat <<'EOF'
usage: tools/package_desktop_ui.sh [--skip-build|--no-build] [--version X] [--out-dir DIR]

  --skip-build, --no-build  Reuse target/dust-desktop-ui instead of building it.
  --version X               Package version (default: packages/desktop_ui/package.blood).
  --out-dir DIR             Output directory (default: target/dist).
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build|--no-build)
      SKIP_BUILD=1
      shift
      ;;
    --version)
      [[ $# -ge 2 ]] || { echo "error: missing value for --version" >&2; exit 1; }
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#--version=}"
      shift
      ;;
    --out-dir)
      [[ $# -ge 2 ]] || { echo "error: missing value for --out-dir" >&2; exit 1; }
      OUT_DIR="$2"
      shift 2
      ;;
    --out-dir=*)
      OUT_DIR="${1#--out-dir=}"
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

if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/^[[:space:]]*version:[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/packages/desktop_ui/package.blood" | head -n 1)"
  if [[ -z "$VERSION" ]]; then
    echo "error: could not read version from packages/desktop_ui/package.blood" >&2
    exit 1
  fi
fi
if ! [[ "$VERSION" =~ ^[A-Za-z0-9][A-Za-z0-9._+-]*$ ]]; then
  echo "error: invalid --version '$VERSION'" >&2
  exit 1
fi
if [[ -n "${SOURCE_DATE_EPOCH:-}" ]] && ! [[ "$SOURCE_DATE_EPOCH" =~ ^[0-9]+$ ]]; then
  echo "error: invalid SOURCE_DATE_EPOCH '$SOURCE_DATE_EPOCH'" >&2
  exit 1
fi

if [[ -z "$OUT_DIR" ]]; then
  OUT_DIR="$ROOT/target/dist"
elif [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$CALLER_PWD/$OUT_DIR"
fi

if [[ ! -d "$ROOT/platform/linux" ]]; then
  echo "error: Linux package templates not found under platform/linux" >&2
  exit 1
fi

cd "$ROOT"

# Prefer the verified Blood 0.0.26 toolchain when present; otherwise use blood from PATH.
BLOOD026="${BLOOD_026_BIN:-}"
if [[ -z "$BLOOD026" ]]; then
  if [[ -x /tmp/opencode/bloodtc/.toolchain/0.0.26/blood ]]; then
    BLOOD026=/tmp/opencode/bloodtc/.toolchain/0.0.26/blood
    BLOOD_STD_STORE="${BLOOD_STD_STORE:-/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store}"
  else
    BLOOD026="$(command -v blood || true)"
  fi
fi
if [[ -n "${BLOOD_STD_STORE:-}" ]]; then
  export BLOOD_STD_STORE
fi
export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"

# Linux UI host toolchain: use the local Clang 19/wgpu-native wrapper when present.
if [[ -z "${BLOOD_CC:-}" && -x /tmp/opencode/llvm/bin/wgpu-clang ]]; then
  export BLOOD_CC=/tmp/opencode/llvm/bin/wgpu-clang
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
export PKG_CONFIG_PATH
if [[ -d /tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu ]]; then
  export LD_LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export LIBRARY_PATH="/tmp/opencode/sysroot/usr/lib/x86_64-linux-gnu:/tmp/opencode/wgpu-native/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
fi

BIN="$ROOT/target/dust-desktop-ui"
if [[ "$SKIP_BUILD" -eq 0 ]]; then
  if [[ -z "$BLOOD026" || ! -x "$BLOOD026" ]]; then
    echo "error: Blood compiler not found (set BLOOD_026_BIN or PATH)" >&2
    exit 1
  fi
  manifest="$ROOT/packages/desktop_ui/package.blood"
  if [[ ! -f "$manifest" ]] || ! grep -Eq '^[[:space:]]*name:[[:space:]]*"dust_desktop_ui"' "$manifest"; then
    echo "error: dust_desktop_ui package not found under packages/desktop_ui" >&2
    exit 1
  fi
  echo "==> Using $("$BLOOD026" --version 2>&1 | head -n 1)"
  echo "==> Building dust_desktop_ui"
  mkdir -p "$ROOT/target"
  "$BLOOD026" build dust_desktop_ui.main --release --opt 3 --lto full -o "$BIN"
fi

if [[ ! -x "$BIN" ]]; then
  echo "error: dust_desktop_ui binary missing or not executable: $BIN" >&2
  echo "hint: build dust_desktop_ui (omit --skip-build) first" >&2
  exit 1
fi
if [[ ! -f "$REPO_ROOT/LICENSE" ]]; then
  echo "error: repository LICENSE not found: $REPO_ROOT/LICENSE" >&2
  exit 1
fi
for f in dust-blood-ui.desktop dust-blood-ui.svg README.md THIRD-PARTY-NOTICES.md install.sh; do
  if [[ ! -f "$ROOT/platform/linux/$f" ]]; then
    echo "error: Linux package template missing: platform/linux/$f" >&2
    exit 1
  fi
done

DIST_NAME="dust-blood-ui-${VERSION}-linux-x86_64"
STAGE="$OUT_DIR/$DIST_NAME"
TARBALL="$OUT_DIR/$DIST_NAME.tar.gz"

mkdir -p "$OUT_DIR"
rm -rf "$STAGE"
rm -f "$TARBALL"

mkdir -p "$STAGE/bin" \
  "$STAGE/share/applications" \
  "$STAGE/share/icons/hicolor/scalable/apps" \
  "$STAGE/share/doc/dust-blood-ui"
chmod 755 "$STAGE" \
  "$STAGE/bin" \
  "$STAGE/share" \
  "$STAGE/share/applications" \
  "$STAGE/share/icons" \
  "$STAGE/share/icons/hicolor" \
  "$STAGE/share/icons/hicolor/scalable" \
  "$STAGE/share/icons/hicolor/scalable/apps" \
  "$STAGE/share/doc" \
  "$STAGE/share/doc/dust-blood-ui"

install -m 755 "$BIN" "$STAGE/bin/dust-desktop-ui"
chmod 755 "$STAGE/bin/dust-desktop-ui"
install -m 644 "$ROOT/platform/linux/dust-blood-ui.desktop" "$STAGE/share/applications/dust-blood-ui.desktop"
chmod 644 "$STAGE/share/applications/dust-blood-ui.desktop"
install -m 644 "$ROOT/platform/linux/dust-blood-ui.svg" "$STAGE/share/icons/hicolor/scalable/apps/dust-blood-ui.svg"
chmod 644 "$STAGE/share/icons/hicolor/scalable/apps/dust-blood-ui.svg"
sed "s/@@VERSION@@/$VERSION/g" "$ROOT/platform/linux/README.md" > "$STAGE/share/doc/dust-blood-ui/README.md"
chmod 644 "$STAGE/share/doc/dust-blood-ui/README.md"
install -m 644 "$ROOT/platform/linux/THIRD-PARTY-NOTICES.md" "$STAGE/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md"
chmod 644 "$STAGE/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md"
install -m 644 "$REPO_ROOT/LICENSE" "$STAGE/share/doc/dust-blood-ui/LICENSE"
chmod 644 "$STAGE/share/doc/dust-blood-ui/LICENSE"
install -m 755 "$ROOT/platform/linux/install.sh" "$STAGE/install.sh"
chmod 755 "$STAGE/install.sh"

for f in \
  bin/dust-desktop-ui \
  share/applications/dust-blood-ui.desktop \
  share/icons/hicolor/scalable/apps/dust-blood-ui.svg \
  share/doc/dust-blood-ui/README.md \
  share/doc/dust-blood-ui/LICENSE \
  share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md \
  install.sh; do
  if [[ ! -f "$STAGE/$f" ]]; then
    echo "error: staged package file missing: $f" >&2
    exit 1
  fi
done

# Deterministic archive ordering/ownership; honor SOURCE_DATE_EPOCH when set.
TAR_ARGS=(--sort=name --owner=0 --group=0 --numeric-owner)
if [[ -n "${SOURCE_DATE_EPOCH:-}" ]]; then
  TAR_ARGS+=(--mtime="@$SOURCE_DATE_EPOCH")
fi
tar -C "$OUT_DIR" "${TAR_ARGS[@]}" -cf - "$DIST_NAME" | gzip -n > "$TARBALL"

echo "==> Package directory: $STAGE"
echo "==> Tarball: $TARBALL ($(du -h "$TARBALL" | cut -f1))"
echo "==> Contents:"
tar -tzf "$TARBALL" | sed 's/^/  /'
