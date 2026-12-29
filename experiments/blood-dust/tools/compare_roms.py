#!/usr/bin/env python3
"""Compare Blood vs Rust DS ROM harness output (ROM_RESULT parity)."""

import argparse
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE.parent
DEFAULT_BLOOD = BASE / "target" / "dust-blood-bench"
DEFAULT_RUST = BASE / "rust-bench" / "target" / "release" / "dust-rust-bench"

PARITY_KEYS = ("fb_hash", "ram_hash", "audio_hash", "audio_samples")
ALL_KEYS = (
    "console",
    "name",
    "frames",
    "ms",
    "ms_per_frame",
    "fps",
    "fb_hash",
    "ram_hash",
    "audio_hash",
    "audio_samples",
    "state_hash",
)
EXTRA_PARITY_KEYS = ("console", "name", "frames", "state_hash")


def parse_rom_result(output):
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


def run_binary(label, binary, rom, frames):
    if not binary.is_file():
        print(f"error: {label} binary not found: {binary}", file=sys.stderr)
        return None
    try:
        proc = subprocess.run(
            [str(binary), "--rom", str(rom), "--frames", str(frames)],
            capture_output=True,
            text=True,
        )
    except OSError as exc:
        print(f"error: failed to run {label} binary {binary}: {exc}", file=sys.stderr)
        return None
    if proc.returncode != 0:
        print(
            f"error: {label} exited with status {proc.returncode}: {binary}",
            file=sys.stderr,
        )
        if proc.stderr.strip():
            print(proc.stderr.strip(), file=sys.stderr)
        if proc.stdout.strip():
            print(proc.stdout.strip(), file=sys.stderr)
        return None
    parsed = parse_rom_result(proc.stdout)
    if parsed is None:
        print(f"error: no ROM_RESULT line from {label} binary: {binary}", file=sys.stderr)
        if proc.stdout.strip():
            print(proc.stdout.strip(), file=sys.stderr)
        return None
    return parsed


def same_value(key, blood, rust):
    if key.endswith("_hash"):
        return blood.lower() == rust.lower()
    return blood == rust


def main():
    parser = argparse.ArgumentParser(
        description="Run Blood and Rust ROM harnesses and compare parity hashes."
    )
    parser.add_argument("rom", nargs="?", help="DS ROM path")
    parser.add_argument("--rom", dest="rom_flag", help="DS ROM path (alternative to positional)")
    parser.add_argument("--frames", type=int, default=30, help="frames to run (default: 30)")
    parser.add_argument("--blood-bin", type=Path, default=DEFAULT_BLOOD)
    parser.add_argument("--rust-bin", type=Path, default=DEFAULT_RUST)
    parser.add_argument(
        "--require-all",
        action="store_true",
        help="require every ROM_RESULT field and also compare console/name/frames/state_hash",
    )
    args = parser.parse_args()

    if args.rom_flag and args.rom:
        parser.error("pass ROM either positionally or with --rom, not both")
    rom = args.rom_flag or args.rom
    if not rom:
        parser.error("missing ROM path")
    if args.frames < 1:
        parser.error("--frames must be >= 1")
    rom_path = Path(rom)
    if not rom_path.is_file():
        print(f"error: ROM not found: {rom_path}", file=sys.stderr)
        return 2

    blood = run_binary("Blood", args.blood_bin, rom_path, args.frames)
    rust = run_binary("Rust", args.rust_bin, rom_path, args.frames)
    if blood is None or rust is None:
        return 2

    keys = list(PARITY_KEYS)
    if args.require_all:
        missing = [
            (side, key)
            for side, data in (("Blood", blood), ("Rust", rust))
            for key in ALL_KEYS
            if key not in data
        ]
        if missing:
            for side, key in missing:
                print(f"error: {side} ROM_RESULT missing field: {key}", file=sys.stderr)
            return 2
        keys.extend(EXTRA_PARITY_KEYS)

    missing = [
        (side, key)
        for side, data in (("Blood", blood), ("Rust", rust))
        for key in PARITY_KEYS
        if key not in data
    ]
    if missing:
        for side, key in missing:
            print(f"error: {side} ROM_RESULT missing field: {key}", file=sys.stderr)
        return 2

    width = max(len(k) for k in keys)
    print(f"{'metric':<{width}}  {'Blood':<20}  {'Rust':<20}  status")
    print(f"{'-' * width}  {'-' * 20}  {'-' * 20}  ------")
    mismatches = []
    for key in keys:
        bv = blood.get(key, "<missing>")
        rv = rust.get(key, "<missing>")
        ok = same_value(key, bv, rv)
        if not ok:
            mismatches.append(key)
        print(f"{key:<{width}}  {bv:<20}  {rv:<20}  {'OK' if ok else 'DIFF'}")

    if mismatches:
        print(f"MISMATCH: {', '.join(mismatches)}")
        return 1
    print("MATCH")
    return 0


if __name__ == "__main__":
    sys.exit(main())
