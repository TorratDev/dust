#!/usr/bin/env bash
# Verify Linux desktop packaging is byte-for-byte reproducible across umasks.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGE="$ROOT/tools/package_desktop_ui.sh"
STATIC_CHECK="$ROOT/platform/check_packaging_static.py"
BIN="$ROOT/target/dust-desktop-ui"

VERSION="0.1.0"
EPOCH="1700000000"
OUT_DIR=""
OUT_DIR_SET=0
KEEP=0

usage() {
  cat <<'EOF'
usage: tools/verify_packaging_repro.sh [--version X] [--epoch N] [--out-dir DIR] [--keep]

  --version X     Package version (default: 0.1.0).
  --epoch N       SOURCE_DATE_EPOCH for both builds (default: 1700000000).
  --out-dir DIR   Output directory (default: temp dir under target/packaging-repro).
  --keep          Keep generated outputs (default: cleanup via trap).
  -h, --help      Show this help.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 && -n "$2" ]] || { echo "error: missing value for --version" >&2; exit 1; }
      VERSION="$2"; shift 2 ;;
    --version=*)
      VERSION="${1#--version=}" ;;
    --epoch)
      [[ $# -ge 2 && -n "$2" ]] || { echo "error: missing value for --epoch" >&2; exit 1; }
      EPOCH="$2"; shift 2 ;;
    --epoch=*)
      EPOCH="${1#--epoch=}" ;;
    --out-dir)
      [[ $# -ge 2 && -n "$2" ]] || { echo "error: missing value for --out-dir" >&2; exit 1; }
      OUT_DIR="$2"; OUT_DIR_SET=1; shift 2 ;;
    --out-dir=*)
      OUT_DIR="${1#--out-dir=}"; OUT_DIR_SET=1 ;;
    --keep)
      KEEP=1; shift ;;
    -h|--help)
      usage; exit 0 ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2; exit 1 ;;
  esac
done

if ! [[ "$VERSION" =~ ^[A-Za-z0-9][A-Za-z0-9._+-]*$ ]]; then
  echo "error: invalid --version '$VERSION'" >&2; exit 1
fi
if ! [[ "$EPOCH" =~ ^[0-9]+$ ]]; then
  echo "error: invalid --epoch '$EPOCH' (must be a non-negative integer)" >&2; exit 1
fi
if [[ ! -x "$BIN" ]]; then
  echo "error: target/dust-desktop-ui missing or not executable: $BIN" >&2
  echo "hint: build dust_desktop_ui first" >&2
  exit 1
fi
if [[ ! -f "$PACKAGE" ]]; then
  echo "error: packaging script not found: $PACKAGE" >&2; exit 1
fi
if [[ ! -f "$STATIC_CHECK" ]]; then
  echo "error: static packaging check not found: $STATIC_CHECK" >&2; exit 1
fi

TEMP_ROOT=0
if [[ "$OUT_DIR_SET" -eq 0 ]]; then
  mkdir -p "$ROOT/target"
  OUT_DIR="$(mktemp -d "$ROOT/target/packaging-repro.XXXXXX")"
  TEMP_ROOT=1
elif [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$PWD/$OUT_DIR"
fi
mkdir -p "$OUT_DIR"

cleanup() {
  if [[ "$KEEP" -eq 1 ]]; then
    echo "==> Kept outputs in $OUT_DIR"
    return
  fi
  rm -rf "$OUT_DIR/a" "$OUT_DIR/b" "$OUT_DIR/a.package.log" "$OUT_DIR/b.package.log" "$OUT_DIR/static-check.log"
  if [[ "$TEMP_ROOT" -eq 1 ]]; then
    rm -rf "$OUT_DIR"
  fi
}
trap cleanup EXIT

A_DIR="$OUT_DIR/a"
B_DIR="$OUT_DIR/b"
rm -rf "$A_DIR" "$B_DIR"
mkdir -p "$A_DIR" "$B_DIR"

FAILURES=0
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; FAILURES=$((FAILURES + 1)); }

run_package() {
  local umask_value="$1" dest="$2" log="$3"
  if (umask "$umask_value"; SOURCE_DATE_EPOCH="$EPOCH" "$PACKAGE" \
      --no-build --version "$VERSION" --out-dir "$dest") >"$log" 2>&1; then
    return 0
  fi
  echo "error: packaging failed (umask $umask_value); log follows:" >&2
  sed 's/^/  /' "$log" >&2
  return 1
}

echo "==> Reproducibility: version=$VERSION epoch=$EPOCH"
if run_package 002 "$A_DIR" "$OUT_DIR/a.package.log"; then
  pass "package build A (umask 002)"
else
  fail "package build A (umask 002)"
fi
sleep 1
if run_package 022 "$B_DIR" "$OUT_DIR/b.package.log"; then
  pass "package build B (umask 022)"
else
  fail "package build B (umask 022)"
fi

if [[ "$FAILURES" -ne 0 ]]; then
  echo "RESULT: FAIL"
  exit 1
fi

locate_tarball() {
  local dir="$1" found=()
  while IFS= read -r f; do found+=("$f"); done < <(find "$dir" -maxdepth 1 -type f -name '*.tar.gz' | sort)
  if [[ "${#found[@]}" -ne 1 ]]; then
    echo "error: expected exactly 1 tarball in $dir, found ${#found[@]}" >&2
    return 1
  fi
  printf '%s\n' "${found[0]}"
}

A_TARBALL="$(locate_tarball "$A_DIR" || true)"
B_TARBALL="$(locate_tarball "$B_DIR" || true)"
if [[ -z "$A_TARBALL" || -z "$B_TARBALL" ]]; then
  fail "locate tarballs"
  echo "RESULT: FAIL"
  exit 1
fi
pass "locate tarballs ($(basename "$A_TARBALL"), $(basename "$B_TARBALL"))"

A_SHA="$(sha256sum "$A_TARBALL" | awk '{print $1}')"
B_SHA="$(sha256sum "$B_TARBALL" | awk '{print $1}')"
if [[ "$A_SHA" == "$B_SHA" ]]; then
  pass "sha256 match ($A_SHA)"
else
  fail "sha256 mismatch (A=$A_SHA B=$B_SHA)"
fi

if cmp -s "$A_TARBALL" "$B_TARBALL"; then
  pass "byte-for-byte cmp match"
else
  fail "byte-for-byte cmp mismatch"
fi

echo "==> Archive contents and modes"
DIST_NAME="dust-blood-ui-${VERSION}-linux-x86_64"
EXPECTED_FILES=(
  "$DIST_NAME/bin/dust-desktop-ui"
  "$DIST_NAME/install.sh"
  "$DIST_NAME/share/applications/dust-blood-ui.desktop"
  "$DIST_NAME/share/icons/hicolor/scalable/apps/dust-blood-ui.svg"
  "$DIST_NAME/share/doc/dust-blood-ui/README.md"
  "$DIST_NAME/share/doc/dust-blood-ui/LICENSE"
  "$DIST_NAME/share/doc/dust-blood-ui/THIRD-PARTY-NOTICES.md"
)

check_archive() {
  local tarball="$1" listing mode path
  listing="$(tar -tvzf "$tarball")"
  local missing=0
  for path in "${EXPECTED_FILES[@]}"; do
    if ! grep -Fq " $path" <<<"$listing"; then
      fail "$(basename "$tarball"): missing $path"
      missing=1
    fi
  done
  [[ "$missing" -eq 0 ]] && pass "$(basename "$tarball"): expected files present"

  local bad_modes=0
  while read -r mode _ _ _ _ path; do
    [[ -n "$path" ]] || continue
    local want=""
    if [[ "$path" == */ ]]; then
      want="drwxr-xr-x"
    elif [[ "$path" == "$DIST_NAME/bin/dust-desktop-ui" || "$path" == "$DIST_NAME/install.sh" ]]; then
      want="-rwxr-xr-x"
    else
      want="-rw-r--r--"
    fi
    if [[ "$mode" != "$want" ]]; then
      fail "$(basename "$tarball"): mode $mode for $path (expected $want)"
      bad_modes=1
    fi
  done <<<"$listing"
  [[ "$bad_modes" -eq 0 ]] && pass "$(basename "$tarball"): tar modes (dirs 755, executables 755, files 644)"
}

check_archive "$A_TARBALL"
check_archive "$B_TARBALL"

echo "==> Static packaging checks"
if python3 "$STATIC_CHECK" >"$OUT_DIR/static-check.log" 2>&1; then
  pass "check_packaging_static.py ($(tail -n 1 "$OUT_DIR/static-check.log"))"
else
  fail "check_packaging_static.py"
  sed 's/^/  /' "$OUT_DIR/static-check.log"
fi

if [[ "$FAILURES" -eq 0 ]]; then
  echo "RESULT: PASS"
  exit 0
fi
echo "RESULT: FAIL ($FAILURES failure(s))"
exit 1
