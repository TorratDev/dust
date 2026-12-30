#!/usr/bin/env bash
# Install the extracted Dust Blood UI Linux package into a prefix.
set -euo pipefail

SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${PREFIX:-/usr/local}"
DESTDIR=""

usage() {
  cat <<'EOF'
usage: ./install.sh [--prefix DIR] [--destdir DIR]

  --prefix DIR    installation prefix (default: /usr/local)
  --destdir DIR   staging root for package builders (default: empty)
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || { echo "error: missing value for --prefix" >&2; exit 1; }
      PREFIX="$2"
      shift 2
      ;;
    --prefix=*)
      PREFIX="${1#--prefix=}"
      shift
      ;;
    --destdir)
      [[ $# -ge 2 ]] || { echo "error: missing value for --destdir" >&2; exit 1; }
      DESTDIR="$2"
      shift 2
      ;;
    --destdir=*)
      DESTDIR="${1#--destdir=}"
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

if [[ -z "$PREFIX" ]]; then
  echo "error: --prefix must not be empty" >&2
  exit 1
fi

BIN="$DESTDIR$PREFIX/bin/dust-desktop-ui"
DESKTOP="$DESTDIR$PREFIX/share/applications/dust-blood-ui.desktop"
ICON="$DESTDIR$PREFIX/share/icons/hicolor/scalable/apps/dust-blood-ui.svg"
DOC="$DESTDIR$PREFIX/share/doc/dust-blood-ui"

for f in bin/dust-desktop-ui share/applications/dust-blood-ui.desktop share/icons/hicolor/scalable/apps/dust-blood-ui.svg share/doc/dust-blood-ui/README.md; do
  if [[ ! -f "$SELF_DIR/$f" ]]; then
    echo "error: package file missing: $SELF_DIR/$f" >&2
    exit 1
  fi
done

install -d "$(dirname "$BIN")" "$(dirname "$DESKTOP")" "$(dirname "$ICON")" "$DOC"
install -m 755 "$SELF_DIR/bin/dust-desktop-ui" "$BIN"
install -m 644 "$SELF_DIR/share/applications/dust-blood-ui.desktop" "$DESKTOP"
install -m 644 "$SELF_DIR/share/icons/hicolor/scalable/apps/dust-blood-ui.svg" "$ICON"
install -m 644 "$SELF_DIR/share/doc/dust-blood-ui/README.md" "$DOC/README.md"
if [[ -f "$SELF_DIR/share/doc/dust-blood-ui/LICENSE" ]]; then
  install -m 644 "$SELF_DIR/share/doc/dust-blood-ui/LICENSE" "$DOC/LICENSE"
fi
if [[ -f "$SELF_DIR/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md" ]]; then
  install -m 644 "$SELF_DIR/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md" "$DOC/THIRD-PARTY-NOTICES.md"
fi

if [[ -z "$DESTDIR" ]]; then
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true
  fi
  has_wgpu=0
  if command -v ldconfig >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep 'libwgpu_native\.so' >/dev/null; then
    has_wgpu=1
  fi
  if [[ "$has_wgpu" -eq 0 && ! -e "$PREFIX/lib/libwgpu_native.so" && ! -e /usr/local/lib/libwgpu_native.so ]]; then
    echo "note: libwgpu_native.so (wgpu-native v29) is not bundled; install it or set LD_LIBRARY_PATH." >&2
  fi
fi

echo "Installed Dust Blood UI to ${DESTDIR}${PREFIX}"
