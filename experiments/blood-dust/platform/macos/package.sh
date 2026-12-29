#!/usr/bin/env bash
# Assemble a redistributable macOS .app bundle for the Blood desktop UI.
# Runs on macOS; see platform/macos/README.md for host requirements.
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REPO_ROOT="$(cd "$ROOT/../.." && pwd)"

SKIP_BUILD=0
VERSION=""
OUT_DIR=""

usage() {
  cat <<'EOF'
usage: platform/macos/package.sh [--skip-build|--no-build] [--version X] [--out-dir DIR]

  --skip-build, --no-build  Reuse target/dust-desktop-ui instead of building it.
  --version X               Package version (default: packages/desktop_ui/package.blood).
  --out-dir DIR             Output directory (default: target/dist).

Environment:
  BLOOD_BIN=path            Blood compiler (default: blood from PATH).
  CODESIGN_IDENTITY=name    Code-sign the .app with this identity (optional).
  CODESIGN_ENTITLEMENTS=plist  Entitlements file passed to codesign (optional).
  NOTARIZE_PROFILE=profile  Submit and staple via xcrun notarytool (optional).
  MACOS_ICON_ICNS=file.icns Optional AppIcon.icns (default: platform/macos/AppIcon.icns).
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

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: macOS packaging must run on macOS (detected $(uname -s))" >&2
  exit 1
fi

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
if ! [[ "$VERSION" =~ ^[0-9]+(\.[0-9]+){0,2}$ ]]; then
  echo "warning: --version '$VERSION' is not a dotted numeric macOS version; CFBundleVersion may be rejected by Gatekeeper" >&2
fi

if [[ -z "$OUT_DIR" ]]; then
  OUT_DIR="$ROOT/target/dist"
elif [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$CALLER_PWD/$OUT_DIR"
fi

export BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"

BIN="$ROOT/target/dust-desktop-ui"
if [[ "$SKIP_BUILD" -eq 0 ]]; then
  BLOOD="${BLOOD_BIN:-}"
  if [[ -z "$BLOOD" ]]; then
    BLOOD="$(command -v blood || true)"
  elif [[ "$BLOOD" != */* ]]; then
    BLOOD="$(command -v "$BLOOD" || true)"
  elif [[ "$BLOOD" != /* ]]; then
    BLOOD="$CALLER_PWD/$BLOOD"
  fi
  if [[ -z "$BLOOD" || ! -x "$BLOOD" ]]; then
    echo "error: Blood compiler not found (set BLOOD_BIN or PATH)" >&2
    exit 1
  fi
  manifest="$ROOT/packages/desktop_ui/package.blood"
  if [[ ! -f "$manifest" ]] || ! grep -Eq '^[[:space:]]*name:[[:space:]]*"dust_desktop_ui"' "$manifest"; then
    echo "error: dust_desktop_ui package not found under packages/desktop_ui" >&2
    exit 1
  fi
  echo "==> Using $("$BLOOD" --version 2>&1 | head -n 1)"
  echo "==> Building dust_desktop_ui"
  mkdir -p "$ROOT/target"
  (cd "$ROOT" && "$BLOOD" build dust_desktop_ui.main --release --opt 3 --lto full -o "$BIN")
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
for f in Info.plist PACKAGE-README.md THIRD-PARTY-NOTICES.md dust-blood-ui.svg; do
  if [[ ! -f "$ROOT/platform/macos/$f" ]]; then
    echo "error: macOS package template missing: platform/macos/$f" >&2
    exit 1
  fi
done

ARCH="$(uname -m)"
DIST_NAME="dust-blood-ui-${VERSION}-macos-${ARCH}"
STAGE="$OUT_DIR/$DIST_NAME"
APP="$STAGE/Dust Blood UI.app"
ZIP="$OUT_DIR/$DIST_NAME.zip"
DMG="$OUT_DIR/$DIST_NAME.dmg"

mkdir -p "$OUT_DIR"
rm -rf "$STAGE"
rm -f "$ZIP" "$DMG"

mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
install -m 755 "$BIN" "$APP/Contents/MacOS/dust-desktop-ui"
sed "s/@@VERSION@@/$VERSION/g" "$ROOT/platform/macos/Info.plist" > "$APP/Contents/Info.plist"
chmod 644 "$APP/Contents/Info.plist"
sed -e "s/@@VERSION@@/$VERSION/g" -e "s/@@ARCH@@/$ARCH/g" \
  "$ROOT/platform/macos/PACKAGE-README.md" > "$APP/Contents/Resources/README.md"
chmod 644 "$APP/Contents/Resources/README.md"
install -m 644 "$REPO_ROOT/LICENSE" "$APP/Contents/Resources/LICENSE"
install -m 644 "$ROOT/platform/macos/THIRD-PARTY-NOTICES.md" "$APP/Contents/Resources/THIRD-PARTY-NOTICES.md"
install -m 644 "$ROOT/platform/macos/dust-blood-ui.svg" "$APP/Contents/Resources/dust-blood-ui.svg"

ICON_SRC="${MACOS_ICON_ICNS:-}"
if [[ -z "$ICON_SRC" && -f "$ROOT/platform/macos/AppIcon.icns" ]]; then
  ICON_SRC="$ROOT/platform/macos/AppIcon.icns"
fi
if [[ -n "$ICON_SRC" ]]; then
  if [[ ! -f "$ICON_SRC" ]]; then
    echo "error: icon not found: $ICON_SRC" >&2
    exit 1
  fi
  install -m 644 "$ICON_SRC" "$APP/Contents/Resources/AppIcon.icns"
elif command -v plutil >/dev/null 2>&1; then
  plutil -remove CFBundleIconFile "$APP/Contents/Info.plist" >/dev/null 2>&1 || true
fi

for f in \
  "Contents/MacOS/dust-desktop-ui" \
  "Contents/Info.plist" \
  "Contents/Resources/README.md" \
  "Contents/Resources/LICENSE" \
  "Contents/Resources/THIRD-PARTY-NOTICES.md" \
  "Contents/Resources/dust-blood-ui.svg"; do
  if [[ ! -f "$APP/$f" ]]; then
    echo "error: staged app file missing: $f" >&2
    exit 1
  fi
done

if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  if ! command -v codesign >/dev/null 2>&1; then
    echo "error: codesign not found (install Xcode Command Line Tools)" >&2
    exit 1
  fi
  SIGN_ARGS=(--force --timestamp --options runtime --sign "$CODESIGN_IDENTITY")
  if [[ -n "${CODESIGN_ENTITLEMENTS:-}" ]]; then
    if [[ ! -f "$CODESIGN_ENTITLEMENTS" ]]; then
      echo "error: entitlements file not found: $CODESIGN_ENTITLEMENTS" >&2
      exit 1
    fi
    SIGN_ARGS+=(--entitlements "$CODESIGN_ENTITLEMENTS")
  fi
  echo "==> Signing with $CODESIGN_IDENTITY"
  codesign "${SIGN_ARGS[@]}" "$APP"
  codesign --verify --deep --strict --verbose=2 "$APP"
else
  echo "==> Skipping code signing (set CODESIGN_IDENTITY to sign)" >&2
fi

echo "==> Creating zip"
if command -v ditto >/dev/null 2>&1; then
  ditto -c -k --keepParent "$APP" "$ZIP"
elif command -v zip >/dev/null 2>&1; then
  (cd "$STAGE" && zip -qry "$ZIP" "Dust Blood UI.app")
else
  echo "error: neither ditto nor zip found to create $ZIP" >&2
  exit 1
fi

if command -v hdiutil >/dev/null 2>&1; then
  echo "==> Creating dmg"
  hdiutil create -volname "Dust Blood UI ${VERSION}" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
fi

if [[ -n "${NOTARIZE_PROFILE:-}" ]]; then
  if [[ -z "${CODESIGN_IDENTITY:-}" ]]; then
    echo "error: NOTARIZE_PROFILE requires CODESIGN_IDENTITY (Developer ID Application)" >&2
    exit 1
  fi
  if ! command -v xcrun >/dev/null 2>&1; then
    echo "error: xcrun not found (install Xcode Command Line Tools)" >&2
    exit 1
  fi
  if [[ -f "$DMG" ]]; then
    echo "==> Notarizing dmg"
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARIZE_PROFILE" --wait
    xcrun stapler staple "$DMG"
  else
    echo "==> Notarizing zip (hdiutil unavailable; zip cannot be stapled)" >&2
    xcrun notarytool submit "$ZIP" --keychain-profile "$NOTARIZE_PROFILE" --wait
  fi
fi

echo "==> App bundle: $APP"
if [[ -f "$ZIP" ]]; then
  echo "==> Zip: $ZIP ($(du -h "$ZIP" | cut -f1))"
fi
if [[ -f "$DMG" ]]; then
  echo "==> Dmg: $DMG ($(du -h "$DMG" | cut -f1))"
fi
