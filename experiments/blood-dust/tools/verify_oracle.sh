#!/usr/bin/env bash
# Verify Blood ROM_RESULT parity against the frozen Rust oracle baseline (F5).
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

FRAMES=30
ROM_PATH=""
JSON_OUT=0
UPDATE=0
SKIP_BUILD=0
GOLDEN="$ROOT/tools/golden_oracle.json"

usage() {
  cat <<'EOF'
usage: tools/verify_oracle.sh [options]

  --rom <path>     Verify/update one ROM instead of the 5 homebrew ROMs.
  --frames N       Frames per ROM (default: 30; golden baseline is for its stored frames).
  --golden <file>  Use another golden baseline file (default: tools/golden_oracle.json).
  --json           Emit a machine-readable JSON summary instead of human output.
  --update         Explicitly regenerate the golden baseline from the Rust oracle
                   (requires the Rust binary; shows a diff; never used for normal verify).
  --skip-build     Do not build target/dust-blood-bench when it already exists.

Golden baseline: tools/golden_oracle.json (Rust oracle frozen before F5 Rust removal).
Normal verification never invokes Rust. Exit 0 on PASS, 1 on mismatch.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --rom)
      [[ $# -ge 2 ]] || { echo "error: missing value for --rom" >&2; exit 1; }
      ROM_PATH="$2"
      shift 2
      ;;
    --rom=*)
      ROM_PATH="${1#--rom=}"
      shift
      ;;
    --frames)
      [[ $# -ge 2 ]] || { echo "error: missing value for --frames" >&2; exit 1; }
      FRAMES="$2"
      shift 2
      ;;
    --frames=*)
      FRAMES="${1#--frames=}"
      shift
      ;;
    --golden)
      [[ $# -ge 2 ]] || { echo "error: missing value for --golden" >&2; exit 1; }
      GOLDEN="$2"
      shift 2
      ;;
    --golden=*)
      GOLDEN="${1#--golden=}"
      shift
      ;;
    --json)
      JSON_OUT=1
      shift
      ;;
    --update)
      UPDATE=1
      shift
      ;;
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

if ! [[ "$FRAMES" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --frames must be a positive integer (got '$FRAMES')" >&2
  exit 1
fi

if [[ -n "$ROM_PATH" && "$ROM_PATH" != /* ]]; then
  if [[ -f "$CALLER_PWD/$ROM_PATH" ]]; then
    ROM_PATH="$CALLER_PWD/$ROM_PATH"
  elif [[ -f "$ROOT/$ROM_PATH" ]]; then
    ROM_PATH="$ROOT/$ROM_PATH"
  fi
fi
if [[ -n "$ROM_PATH" && ! -f "$ROM_PATH" ]]; then
  echo "error: ROM not found: $ROM_PATH" >&2
  exit 1
fi
case "$GOLDEN" in
  /*) ;;
  *) if [[ -f "$CALLER_PWD/$GOLDEN" && "$GOLDEN" == */* ]]; then GOLDEN="$CALLER_PWD/$GOLDEN"; fi ;;
esac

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

BENCH_BIN="${DUST_BLOOD_BENCH_BIN:-$ROOT/target/dust-blood-bench}"
RUST_BIN="${DUST_RUST_BENCH_BIN:-$ROOT/rust-bench/target/release/dust-rust-bench}"
ROMS_DIR="$ROOT/target/roms"
HOMEBREW_ROMS=(
  homebrew_ds.nds
  homebrew_ds_bg4.nds
  homebrew_ds_obj.nds
  homebrew_ds_affine.nds
  homebrew_ds_3d.nds
)

# Generate homebrew ROMs when the default 5-ROM set is needed and any are missing.
need_roms=0
if [[ -z "$ROM_PATH" ]]; then
  for rom in "${HOMEBREW_ROMS[@]}"; do
    [[ -f "$ROMS_DIR/$rom" ]] || need_roms=1
  done
fi
if [[ "$need_roms" -eq 1 ]]; then
  echo "==> Generating homebrew ROMs" >&2
  mkdir -p "$ROMS_DIR"
  if ! python3 "$ROOT/tools/gen_homebrew_roms.py" "$ROMS_DIR" >/dev/null; then
    echo "error: failed to generate homebrew ROMs in $ROMS_DIR" >&2
    exit 1
  fi
fi

if [[ "$UPDATE" -eq 1 ]]; then
  if [[ ! -x "$RUST_BIN" ]]; then
    if [[ "$SKIP_BUILD" -eq 1 || ! -f "$ROOT/rust-bench/Cargo.toml" ]]; then
      echo "error: Rust oracle binary missing: $RUST_BIN" >&2
      exit 1
    fi
    echo "==> Building Rust oracle" >&2
    cargo build --release --manifest-path "$ROOT/rust-bench/Cargo.toml" >&2
  fi
  if [[ ! -x "$RUST_BIN" ]]; then
    echo "error: Rust oracle binary missing after build: $RUST_BIN" >&2
    exit 1
  fi
else
  stale=0
  if [[ -x "$BENCH_BIN" ]]; then
    if find "$ROOT/packages" "$ROOT/workspace.blood" -type f \( -name '*.blood' -o -name '*.c' -o -name '*.h' -o -name 'package.lock' \) -newer "$BENCH_BIN" -print -quit 2>/dev/null | grep -q .; then
      stale=1
    fi
  fi
  if [[ ! -x "$BENCH_BIN" || "$stale" -eq 1 ]]; then
    if [[ "$SKIP_BUILD" -eq 1 ]]; then
      if [[ ! -x "$BENCH_BIN" ]]; then
        echo "error: Blood bench binary missing: $BENCH_BIN" >&2
        echo "hint: drop --skip-build or build dust_bench_cli.main first" >&2
        exit 1
      fi
    else
      if [[ -z "$BLOOD026" || ! -x "$BLOOD026" ]]; then
        echo "error: Blood compiler not found (set BLOOD_026_BIN or PATH)" >&2
        exit 1
      fi
      echo "==> Building dust_blood_bench ($("$BLOOD026" --version 2>&1 | head -n 1))" >&2
      mkdir -p "$ROOT/target"
      "$BLOOD026" build dust_bench_cli.main --release --opt 3 --lto full -o "$BENCH_BIN" >&2
    fi
  fi
  if [[ ! -x "$BENCH_BIN" ]]; then
    echo "error: Blood bench binary missing: $BENCH_BIN" >&2
    exit 1
  fi
fi

RUST_SHA=""
if [[ "$UPDATE" -eq 1 ]]; then
  RUST_SHA="$(sha256sum "$RUST_BIN" | awk '{print $1}')"
fi

export VERIFY_ORACLE_GOLDEN="$GOLDEN"
export VERIFY_ORACLE_FRAMES="$FRAMES"
export VERIFY_ORACLE_ROM="$ROM_PATH"
export VERIFY_ORACLE_JSON="$JSON_OUT"
export VERIFY_ORACLE_UPDATE="$UPDATE"
export VERIFY_ORACLE_BENCH_BIN="$BENCH_BIN"
export VERIFY_ORACLE_RUST_BIN="$RUST_BIN"
export VERIFY_ORACLE_RUST_SHA="$RUST_SHA"
export VERIFY_ORACLE_ROOT="$ROOT"
export VERIFY_ORACLE_ROMS_DIR="$ROMS_DIR"
export VERIFY_ORACLE_ROMS="${HOMEBREW_ROMS[*]}"

python3 - <<'PY'
import difflib
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = "dust-golden-oracle"
VERSION = 1
FIELDS = ("console", "name", "frames", "fb_hash", "ram_hash", "audio_hash", "audio_samples", "state_hash")
PARITY_FIELDS = ("fb_hash", "ram_hash", "audio_hash", "audio_samples", "state_hash")

golden_path = Path(os.environ["VERIFY_ORACLE_GOLDEN"])
frames = int(os.environ["VERIFY_ORACLE_FRAMES"])
rom_override = os.environ["VERIFY_ORACLE_ROM"]
json_out = os.environ["VERIFY_ORACLE_JSON"] == "1"
update = os.environ["VERIFY_ORACLE_UPDATE"] == "1"
bench_bin = Path(os.environ["VERIFY_ORACLE_BENCH_BIN"])
rust_bin = Path(os.environ["VERIFY_ORACLE_RUST_BIN"])
rust_sha = os.environ["VERIFY_ORACLE_RUST_SHA"]
root = Path(os.environ["VERIFY_ORACLE_ROOT"])
roms_dir = Path(os.environ["VERIFY_ORACLE_ROMS_DIR"])
homebrew = os.environ["VERIFY_ORACLE_ROMS"].split()
git_rels = []
for rom in homebrew:
    git_rels.append(f"target/roms/{rom}")


def parse_rom_result(output: str):
    result = None
    for line in output.splitlines():
        line = line.strip()
        if not line.startswith("ROM_RESULT "):
            continue
        fields = {}
        for token in line.split()[1:]:
            if "=" in token:
                key, value = token.split("=", 1)
                fields[key] = value
        result = fields
    return result


def run_bench(label, binary, rom, frames):
    if not binary.is_file():
        return None, f"{label} binary not found: {binary}"
    try:
        proc = subprocess.run(
            [str(binary), "--rom", str(rom), "--frames", str(frames)],
            capture_output=True,
            text=True,
            timeout=600,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return None, f"failed to run {label} binary {binary}: {exc}"
    if proc.returncode != 0:
        tail = (proc.stderr.strip() or proc.stdout.strip()).splitlines()[-5:]
        return None, f"{label} exited with status {proc.returncode}" + (": " + " | ".join(tail) if tail else "")
    parsed = parse_rom_result(proc.stdout)
    if parsed is None:
        return None, f"no ROM_RESULT line from {label} binary: {binary}"
    return parsed, None


def target_roms():
    if rom_override:
        p = Path(rom_override)
        return [(p.name, p)]
    result = []
    for name in homebrew:
        result.append((name, roms_dir / name))
    return result


def capture_roms(binary):
    captured = {}
    errors = []
    for name, path in target_roms():
        if not path.is_file():
            errors.append(f"{name}: ROM not found: {path}")
            continue
        fields, err = run_bench("Rust" if binary == rust_bin else "Blood", binary, path, frames)
        if err:
            errors.append(f"{name}: {err}")
            continue
        captured[name] = {k: fields[k] for k in FIELDS if k in fields}
        missing = [k for k in FIELDS if k not in fields]
        if missing:
            errors.append(f"{name}: ROM_RESULT missing field(s): {', '.join(missing)}")
    return captured, errors


def same_value(key, actual, expected):
    if key.endswith("_hash"):
        return str(actual).lower() == str(expected).lower()
    return str(actual) == str(expected)


def required_keys(record):
    return [k for k in PARITY_FIELDS if k != "state_hash" or k in record]


def write_golden(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2, sort_keys=False) + "\n", encoding="utf-8")


if update:
    old_text = golden_path.read_text(encoding="utf-8") if golden_path.is_file() else ""
    old_data = {}
    if old_text:
        try:
            old_data = json.loads(old_text)
        except json.JSONDecodeError:
            old_data = {}
    captured, errors = capture_roms(rust_bin)
    if errors:
        for e in errors:
            print(f"error: {e}", file=sys.stderr)
        sys.exit(2)
    roms = dict(old_data.get("roms", {}))
    roms.update(captured)
    all_names = homebrew if not rom_override else list(roms.keys())
    roms = {name: roms[name] for name in all_names if name in roms}
    commands = []
    for name in roms:
        if rom_override:
            rel = Path(rom_override).name
        else:
            rel = f"target/roms/{name}"
        commands.append(f"./rust-bench/target/release/dust-rust-bench --rom {rel} --frames {frames}")
    new_data = {
        "schema": SCHEMA,
        "version": VERSION,
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        "frames": frames,
        "oracle": {
            "name": "dust-rust-bench",
            "source": "rust-bench",
            "binary": "rust-bench/target/release/dust-rust-bench",
            "sha256": rust_sha,
            "frozen": True,
            "note": "Rust oracle baseline frozen for F5 Rust removal; verifier must not require Rust.",
        },
        "source_commands": commands,
        "parity_fields": list(PARITY_FIELDS),
        "roms": roms,
    }
    new_text = json.dumps(new_data, indent=2, sort_keys=False) + "\n"
    if old_text:
        diff = list(
            difflib.unified_diff(
                old_text.splitlines(keepends=True),
                new_text.splitlines(keepends=True),
                fromfile=str(golden_path),
                tofile=str(golden_path) + " (new)",
            )
        )
        if diff:
            sys.stdout.write("".join(diff))
    write_golden(golden_path, new_data)
    if json_out:
        print(json.dumps({
            "mode": "update",
            "golden": str(golden_path),
            "frames": frames,
            "roms": list(roms.keys()),
            "rust_sha256": rust_sha,
            "updated": True,
        }, indent=2))
    else:
        print(f"UPDATED {golden_path} ({len(roms)} ROM(s), frames={frames})")
    sys.exit(0)

if not golden_path.is_file():
    print(f"error: golden baseline not found: {golden_path}", file=sys.stderr)
    print("hint: generate it once with --update while the Rust oracle binary exists", file=sys.stderr)
    sys.exit(2)
try:
    golden = json.loads(golden_path.read_text(encoding="utf-8"))
except json.JSONDecodeError as exc:
    print(f"error: invalid JSON in {golden_path}: {exc}", file=sys.stderr)
    sys.exit(2)

golden_frames = golden.get("frames")
if golden_frames != frames:
    print(
        f"error: golden baseline {golden_path} is for frames={golden_frames}, requested --frames {frames}",
        file=sys.stderr,
    )
    print("hint: use the baseline's frames or explicitly regenerate with --update", file=sys.stderr)
    sys.exit(2)

golden_roms = golden.get("roms", {})
results = []
failed = 0

for name, path in target_roms():
    entry = golden_roms.get(name)
    if entry is None:
        results.append({"rom": name, "status": "FAIL", "error": "not present in golden baseline", "mismatches": {}})
        failed += 1
        if not json_out:
            print(f"FAIL  {name:<28} (not in golden baseline)")
        continue
    fields, err = run_bench("Blood", bench_bin, path, frames) if path.is_file() else (None, f"ROM not found: {path}")
    if err:
        results.append({"rom": name, "status": "FAIL", "error": err, "mismatches": {}})
        failed += 1
        if not json_out:
            print(f"FAIL  {name:<28} ({err})")
        continue
    mismatches = {}
    missing = []
    for key in required_keys(entry):
        if key not in fields:
            missing.append(key)
            mismatch = True
            mismatches[key] = {"actual": "<missing>", "expected": entry.get(key)}
            continue
        same = same_value(key, fields[key], entry[key])
        if not same:
            mismatches[key] = {"actual": fields[key], "expected": entry[key]}
    if mismatches:
        failed += 1
        detail = ", ".join(f"{k}: got {v['actual']} expected {v['expected']}" for k, v in mismatches.items())
        results.append({"rom": name, "status": "FAIL", "error": None, "mismatches": mismatches})
        if not json_out:
            print(f"FAIL  {name:<28} {detail}")
    else:
        results.append({"rom": name, "status": "PASS", "error": None, "mismatches": {}})
        if not json_out:
            print(f"PASS  {name:<28} fb_hash={fields.get('fb_hash')} ram_hash={fields.get('ram_hash')} audio_hash={fields.get('audio_hash')} audio_samples={fields.get('audio_samples')} state_hash={fields.get('state_hash', '<absent>')}")

total = len(results)
passed = total - failed
if json_out:
    print(json.dumps({
        "mode": "verify",
        "golden": str(golden_path),
        "frames": frames,
        "total": total,
        "passed": passed,
        "failed": failed,
        "result": "PASS" if failed == 0 else "FAIL",
        "results": results,
    }, indent=2))
else:
    print()
    if failed == 0:
        print(f"RESULT: PASS ({passed}/{total})")
    else:
        print(f"RESULT: FAIL ({failed}/{total} failed)")
sys.exit(0 if failed == 0 else 1)
PY
