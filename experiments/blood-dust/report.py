#!/usr/bin/env python3
"""Interleaved Blood vs Rust benchmark runner, checksum gate, and Markdown reporter."""

from __future__ import annotations

import argparse
import math
import os
import statistics
import subprocess
import sys
from collections import defaultdict
from typing import Dict, List, Optional, Tuple

MEGA_UNITS = {"MIPS", "Mpx/s", "Mword/s", "Msamp/s", "MB/s"}
RAW_UNITS = {"blk/s", "sh/s"}


def parse_kv_line(line: str, prefix: str) -> Optional[Dict[str, str]]:
    line = line.strip()
    if not line.startswith(prefix + " "):
        return None
    fields: Dict[str, str] = {}
    for token in line.split()[1:]:
        if "=" in token:
            k, v = token.split("=", 1)
            fields[k] = v
    return fields


def run_with_rss(cmd: List[str]) -> Tuple[str, int]:
    """Run command capturing stdout and exact per-child peak RSS (KB on Linux)."""
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None and proc.stderr is not None
    # Read pipes before wait4 to avoid deadlocking on full buffers.
    stdout_data = proc.stdout.read()
    stderr_data = proc.stderr.read()
    _, status, rusage = os.wait4(proc.pid, 0)
    exit_code = os.waitstatus_to_exitcode(status)
    if exit_code != 0:
        sys.stderr.write(f"error: command failed ({exit_code}): {' '.join(cmd)}\n")
        if stderr_data:
            sys.stderr.write(stderr_data)
        sys.exit(exit_code if exit_code > 0 else 1)
    # On Linux ru_maxrss is in KiB; on macOS it is bytes.
    rss_kb = int(rusage.ru_maxrss // 1024) if sys.platform == "darwin" else int(rusage.ru_maxrss)
    return stdout_data, rss_kb


def parse_bench_output(stdout: str, child_rss_kb: int) -> List[Dict[str, object]]:
    rows: List[Dict[str, object]] = []
    for line in stdout.splitlines():
        kv = parse_kv_line(line, "BENCH")
        if kv is None:
            continue
        reported_rss = int(kv.get("rss_kb", "0"))
        rows.append(
            {
                "console": kv["console"],
                "tier": kv.get("tier", "micro"),
                "name": kv["name"],
                "unit": kv["unit"],
                "ns": int(kv["ns"]),
                "ops": int(kv["ops"]),
                "p50_ns": int(kv.get("p50_ns", "0")),
                "p99_ns": int(kv.get("p99_ns", "0")),
                "rss_kb": max(reported_rss, child_rss_kb),
                "checksum": int(kv["checksum"]),
            }
        )
    return rows


def compute_throughput(ops: float, ns: float, unit: str) -> float:
    if ns <= 0.0:
        return 0.0
    sec = ns / 1e9
    if unit in MEGA_UNITS:
        return (ops / 1e6) / sec
    if unit in RAW_UNITS:
        return ops / sec
    return ops / sec


def fmt_tput(val: float) -> str:
    if val >= 100.0:
        return f"{val:,.1f}"
    if val >= 10.0:
        return f"{val:,.2f}"
    return f"{val:,.3f}"


def fmt_kb(n: int) -> str:
    return f"{n / 1024.0:,.1f} KiB" if n > 0 else "n/a"


def fmt_hex64(val: int) -> str:
    return f"`0x{val:016x}`"


def fmt_lat(p50_ns: float, p99_ns: float) -> str:
    return f"{p50_ns / 1000.0:.2f} / {p99_ns / 1000.0:.2f}"


def aggregate(samples: List[Dict[str, object]]) -> Dict[str, object]:
    ns = float(statistics.median(int(s["ns"]) for s in samples))
    ops = float(statistics.median(int(s["ops"]) for s in samples))
    p50_ns = float(statistics.median(int(s["p50_ns"]) for s in samples))
    p99_ns = float(statistics.median(int(s["p99_ns"]) for s in samples))
    rss_kb = float(statistics.median(int(s["rss_kb"]) for s in samples))
    unit = str(samples[0]["unit"])
    return {
        "console": str(samples[0]["console"]),
        "tier": str(samples[0]["tier"]),
        "name": str(samples[0]["name"]),
        "unit": unit,
        "ns": ns,
        "ops": ops,
        "tput": compute_throughput(ops, ns, unit),
        "p50_ns": p50_ns,
        "p99_ns": p99_ns,
        "rss_kb": rss_kb,
        "checksum": int(samples[0]["checksum"]),
    }


def run_homebrew_suite(args: argparse.Namespace) -> int:
    """Generate deterministic homebrew ROMs and enforce 100% Blood vs Rust FNV-1a parity."""
    script_dir = os.path.dirname(os.path.abspath(__file__))
    gen_script = os.path.join(script_dir, "tools", "gen_homebrew_roms.py")
    roms_dir = os.path.abspath(args.roms_dir)
    if not os.path.exists(gen_script):
        sys.stderr.write(f"error: missing ROM generator: {gen_script}\n")
        return 1
    gen_proc = subprocess.run(
        [sys.executable, gen_script, roms_dir],
        capture_output=True,
        text=True,
    )
    if gen_proc.returncode != 0:
        sys.stderr.write("error: gen_homebrew_roms.py failed\n")
        if gen_proc.stderr:
            sys.stderr.write(gen_proc.stderr)
        return gen_proc.returncode or 1

    targets = [
        ("ds", "homebrew_ds.nds"),
        ("3ds", "homebrew_3ds.3dsx"),
        ("switch", "homebrew_nx.nro"),
    ]
    blood_runs: Dict[str, List[Dict[str, object]]] = defaultdict(list)
    rust_runs: Dict[str, List[Dict[str, object]]] = defaultdict(list)

    for run_idx in range(args.runs):
        for console, filename in targets:
            rom_path = os.path.join(roms_dir, filename)
            order = [
                ("blood", [args.blood_bin, "--rom", rom_path, "--frames", str(args.frames)]),
                ("rust", [args.rust_bin, "--rom", rom_path, "--frames", str(args.frames)]),
            ]
            if run_idx % 2 == 1:
                order.reverse()
            for label, cmd in order:
                out, rss_kb = run_with_rss(cmd)
                rows = [r for r in parse_bench_output(out, rss_kb) if str(r["tier"]) == "rom"]
                if not rows:
                    sys.stderr.write(f"error: no tier=rom BENCH line for {label} on {filename}\n")
                    return 1
                row = rows[0]
                if label == "blood":
                    blood_runs[console].append(row)
                else:
                    rust_runs[console].append(row)

    mismatches: List[str] = []
    for console, filename in targets:
        b_list = blood_runs.get(console, [])
        r_list = rust_runs.get(console, [])
        b_checks = {int(s["checksum"]) for s in b_list}
        r_checks = {int(s["checksum"]) for s in r_list}
        if len(b_list) != args.runs or len(r_list) != args.runs:
            mismatches.append(f"homebrew/{console}/{filename}: incomplete results (blood={len(b_list)}, rust={len(r_list)})")
        elif len(b_checks) != 1:
            mismatches.append(f"homebrew/{console}/{filename}: inconsistent Blood checksums {sorted(hex(c) for c in b_checks)}")
        elif len(r_checks) != 1:
            mismatches.append(f"homebrew/{console}/{filename}: inconsistent Rust checksums {sorted(hex(c) for c in r_checks)}")
        elif b_checks != r_checks:
            mismatches.append(
                f"homebrew/{console}/{filename}: Blood={sorted(hex(c) for c in b_checks)} vs Rust={sorted(hex(c) for c in r_checks)}"
            )

    if mismatches:
        sys.stderr.write("FATAL: FNV-1a checksum mismatch detected!\n")
        for m in mismatches:
            sys.stderr.write(f"  - {m}\n")
        return 2

    print(f"## Homebrew ROM Parity (`suite=homebrew`, frames=`{args.frames}`, runs=`{args.runs}` interleaved)")
    print()
    print("`Blood/Rust` is speed ratio (`rust_ms / blood_ms`, `>1.00x` means Blood is faster). Checksums verified 100% identical.")
    print()
    print("| Console | ROM | Frames | Blood (ms) | Rust (ms) | Blood/Rust | Checksum | Parity |")
    print("|---|---|---:|---:|---:|---:|---|---|")
    for console, filename in targets:
        b_list = blood_runs[console]
        r_list = rust_runs[console]
        b_ms = float(statistics.median(int(s["ns"]) for s in b_list)) / 1e6
        r_ms = float(statistics.median(int(s["ns"]) for s in r_list)) / 1e6
        ratio = (r_ms / b_ms) if b_ms > 0.0 else 0.0
        chk = int(b_list[0]["checksum"])
        print(
            f"| `{console}` | `{filename}` | {args.frames} | {b_ms:,.2f} | {r_ms:,.2f} | "
            f"**{ratio:.2f}x** | {fmt_hex64(chk)} | PASS |"
        )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Run and compare Blood vs Rust benchmarks.")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--suite", choices=["all", "ds", "3ds", "switch", "e2e", "homebrew"], default="all")
    parser.add_argument("--homebrew", action="store_true", help="Alias for --suite homebrew.")
    parser.add_argument(
        "--roms-dir",
        default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "target", "roms"),
        help="Output directory for generated homebrew ROMs.",
    )
    parser.add_argument("--frames", type=int, default=30, help="Frames per ROM in homebrew suite.")
    parser.add_argument("--blood-bin", default="target/dust-blood-bench")
    parser.add_argument("--rust-bin", default="rust-bench/target/release/dust-rust-bench")
    parser.add_argument("--blood-check-s", default="n/a")
    parser.add_argument("--rust-check-s", default="n/a")
    parser.add_argument("--blood-build-s", default="n/a")
    parser.add_argument("--rust-build-s", default="n/a")
    parser.add_argument("--blood-size", type=int, default=0)
    parser.add_argument("--blood-stripped", type=int, default=0)
    parser.add_argument("--rust-size", type=int, default=0)
    parser.add_argument("--rust-stripped", type=int, default=0)
    parser.add_argument("--wasm-path", default="target/dust_wasm_bench.wasm")
    parser.add_argument("--wasm-runner", default="packages/wasm-bench/run_wasm.mjs")
    parser.add_argument("--wasm-build-s", default="n/a")
    parser.add_argument("--wasm-size", type=int, default=0)
    parser.add_argument("--wasm-gzip-size", type=int, default=0)
    parser.add_argument("--e2e-wasm-path", default="target/dust_blood.wasm")
    parser.add_argument("--e2e-wasm-runner", default="packages/wasm/run_e2e_wasm.mjs")
    parser.add_argument("--e2e-wasm-build-s", default="n/a")
    parser.add_argument("--e2e-wasm-size", type=int, default=0)
    parser.add_argument("--e2e-wasm-gzip-size", type=int, default=0)
    parser.add_argument("--skip-wasm", action="store_true")
    args = parser.parse_args()

    if args.runs < 1:
        sys.stderr.write("error: --runs must be >= 1\n")
        return 1
    if args.frames < 1:
        sys.stderr.write("error: --frames must be >= 1\n")
        return 1

    if args.homebrew:
        args.suite = "homebrew"
    if args.suite == "homebrew":
        return run_homebrew_suite(args)

    blood_cmd = [args.blood_bin, "--suite", args.suite]
    rust_cmd = [args.rust_bin, "--suite", args.suite]

    blood_samples: Dict[Tuple[str, str], List[Dict[str, object]]] = defaultdict(list)
    rust_samples: Dict[Tuple[str, str], List[Dict[str, object]]] = defaultdict(list)
    blood_e2e_samples: Dict[Tuple[str, str], List[Dict[str, object]]] = defaultdict(list)
    rust_e2e_samples: Dict[Tuple[str, str], List[Dict[str, object]]] = defaultdict(list)
    ref_samples: Dict[Tuple[str, str], List[Dict[str, object]]] = defaultdict(list)
    blood_rss_runs: List[int] = []
    rust_rss_runs: List[int] = []

    for run_idx in range(args.runs):
        order = [("blood", blood_cmd), ("rust", rust_cmd)]
        if run_idx % 2 == 1:
            order.reverse()
        for label, cmd in order:
            out, rss_kb = run_with_rss(cmd)
            rows = parse_bench_output(out, rss_kb)
            if label == "blood":
                blood_rss_runs.append(rss_kb)
            else:
                rust_rss_runs.append(rss_kb)
            for row in rows:
                key = (str(row["console"]), str(row["name"]))
                tier = str(row["tier"])
                if tier == "ref":
                    ref_samples[key].append(row)
                elif tier == "e2e":
                    if label == "blood":
                        blood_e2e_samples[key].append(row)
                    else:
                        rust_e2e_samples[key].append(row)
                elif tier == "micro":
                    if label == "blood":
                        blood_samples[key].append(row)
                    else:
                        rust_samples[key].append(row)

    console_order = {"ds": 0, "3ds": 1, "switch": 2}
    sort_key = lambda k: (console_order.get(k[0], 99), k[0], k[1])

    # Checksum verification gate: 100% FNV-1a equality across every tier=micro and tier=e2e workload.
    mismatches: List[str] = []
    all_micro_keys = sorted(set(blood_samples.keys()) | set(rust_samples.keys()), key=sort_key)
    all_e2e_keys = sorted(set(blood_e2e_samples.keys()) | set(rust_e2e_samples.keys()), key=sort_key)

    def verify_tier(tier_name: str, keys: List[Tuple[str, str]], b_map: Dict[Tuple[str, str], List[Dict[str, object]]], r_map: Dict[Tuple[str, str], List[Dict[str, object]]]) -> None:
        for key in keys:
            b_list = b_map.get(key, [])
            r_list = r_map.get(key, [])
            b_checks = {int(s["checksum"]) for s in b_list}
            r_checks = {int(s["checksum"]) for s in r_list}
            if len(b_checks) > 1:
                mismatches.append(f"{tier_name}/{key[0]}/{key[1]}: inconsistent Blood checksums {sorted(hex(c) for c in b_checks)}")
            if len(r_checks) > 1:
                mismatches.append(f"{tier_name}/{key[0]}/{key[1]}: inconsistent Rust checksums {sorted(hex(c) for c in r_checks)}")
            if b_checks and r_checks and b_checks != r_checks:
                mismatches.append(
                    f"{tier_name}/{key[0]}/{key[1]}: Blood={sorted(hex(c) for c in b_checks)} vs Rust={sorted(hex(c) for c in r_checks)}"
                )

    verify_tier("micro", all_micro_keys, blood_samples, rust_samples)
    verify_tier("e2e", all_e2e_keys, blood_e2e_samples, rust_e2e_samples)

    wasm_rows: List[Dict[str, str]] = []
    wasm_e2e_rows: List[Dict[str, str]] = []
    if not args.skip_wasm and os.path.exists(args.wasm_path) and os.path.exists(args.wasm_runner):
        wasm_out, _ = run_with_rss(["node", args.wasm_runner, args.wasm_path])
        for line in wasm_out.splitlines():
            kv = parse_kv_line(line, "WASM")
            if kv is not None:
                wasm_rows.append(kv)
    if not args.skip_wasm and os.path.exists(args.e2e_wasm_path) and os.path.exists(args.e2e_wasm_runner):
        we_out, _ = run_with_rss(["node", args.e2e_wasm_runner, args.e2e_wasm_path])
        for line in we_out.splitlines():
            kv = parse_kv_line(line, "WASM_E2E")
            if kv is not None:
                wasm_e2e_rows.append(kv)
                if kv.get("name") == "ds_wasm_60f":
                    ds_key = ("ds", "ds_e2e_headless_60f")
                    if ds_key in rust_e2e_samples:
                        native_chk = int(rust_e2e_samples[ds_key][0]["checksum"])
                        wasm_chk = int(kv["checksum"])
                        if wasm_chk != native_chk:
                            mismatches.append(
                                f"wasm/ds/ds_wasm_60f: WASM={hex(wasm_chk)} vs RustNative={hex(native_chk)}"
                            )

    if mismatches:
        sys.stderr.write("FATAL: FNV-1a checksum mismatch detected!\n")
        for m in mismatches:
            sys.stderr.write(f"  - {m}\n")
        return 2

    blood_peak_rss = statistics.median(blood_rss_runs) if blood_rss_runs else 0
    rust_peak_rss = statistics.median(rust_rss_runs) if rust_rss_runs else 0

    print(f"## Summary (suite=`{args.suite}`, runs=`{args.runs}` interleaved)")
    print()
    print("| Metric | Blood | Rust |")
    print("|---|---:|---:|")
    print(f"| Typecheck (`check`) | {args.blood_check_s} s | {args.rust_check_s} s |")
    print(f"| Release build | {args.blood_build_s} s | {args.rust_build_s} s |")
    print(f"| Binary size (unstripped) | {fmt_kb(args.blood_size)} | {fmt_kb(args.rust_size)} |")
    print(f"| Binary size (stripped) | {fmt_kb(args.blood_stripped)} | {fmt_kb(args.rust_stripped)} |")
    print(f"| Median peak RSS | {blood_peak_rss:,.0f} KiB | {rust_peak_rss:,.0f} KiB |")
    if not args.skip_wasm:
        print(f"| WASM smoke build / raw / gzip-9 | {args.wasm_build_s} s / {fmt_kb(args.wasm_size)} / {fmt_kb(args.wasm_gzip_size)} | n/a |")
        if args.e2e_wasm_size > 0:
            print(f"| WASM full core build / raw / gzip-9 | {args.e2e_wasm_build_s} s / {fmt_kb(args.e2e_wasm_size)} / {fmt_kb(args.e2e_wasm_gzip_size)} | n/a |")
    print()

    if wasm_rows:
        print("## Blood WASM Smoke (Node 22 / V8)")
        print()
        print("| Target | Time (ms) | Checksum |")
        print("|---|---:|---|")
        for row in wasm_rows:
            chk = int(row["checksum"])
            print(f"| `{row['name']}` | {row['ms']} | {fmt_hex64(chk)} |")
        print()

    if wasm_e2e_rows:
        print("## Blood Full Core WASM E2E (Node 22 / V8, 0 imports)")
        print()
        print("| Target | Frames | Time (ms) | FPS | Checksum |")
        print("|---|---:|---:|---:|---|")
        for row in wasm_e2e_rows:
            chk = int(row["checksum"])
            print(f"| `{row['name']}` | {row.get('frames', '60')} | {row['ms']} | {row.get('fps', 'n/a')} | {fmt_hex64(chk)} |")
        print()

    ratios_by_console: Dict[str, List[float]] = defaultdict(list)
    e2e_ratios_by_console: Dict[str, List[float]] = defaultdict(list)
    unpaired_count = 0

    if all_micro_keys:
        print("## Parity Benchmarks (`tier=micro`)")
        print()
        print("`Blood/Rust` is throughput ratio (`>1.00x` means Blood is faster). Checksums verified 100% identical.")
        print()
        print("| Console | Workload | Unit | Blood tput | Rust tput | Blood/Rust | Blood p50/p99 (µs) | Rust p50/p99 (µs) | Checksum |")
        print("|---|---|---|---:|---:|---:|---:|---:|---|")

        for key in all_micro_keys:
            b_list = blood_samples.get(key)
            r_list = rust_samples.get(key)
            if b_list and r_list:
                b = aggregate(b_list)
                r = aggregate(r_list)
                ratio = (float(b["tput"]) / float(r["tput"])) if float(r["tput"]) > 0.0 else 0.0
                ratios_by_console[str(b["console"])].append(ratio)
                print(
                    f"| `{b['console']}` | `{b['name']}` | `{b['unit']}` | "
                    f"{fmt_tput(float(b['tput']))} | {fmt_tput(float(r['tput']))} | **{ratio:.2f}x** | "
                    f"{fmt_lat(float(b['p50_ns']), float(b['p99_ns']))} | "
                    f"{fmt_lat(float(r['p50_ns']), float(r['p99_ns']))} | "
                    f"{fmt_hex64(int(b['checksum']))} |"
                )
            else:
                unpaired_count += 1
                side = "Blood" if b_list else "Rust"
                row = aggregate(b_list if b_list else r_list)  # type: ignore[arg-type]
                b_str = fmt_tput(float(row["tput"])) if b_list else "missing"
                r_str = fmt_tput(float(row["tput"])) if r_list else "missing"
                b_lat = fmt_lat(float(row["p50_ns"]), float(row["p99_ns"])) if b_list else "n/a"
                r_lat = fmt_lat(float(row["p50_ns"]), float(row["p99_ns"])) if r_list else "n/a"
                print(
                    f"| `{row['console']}` | `{row['name']}` | `{row['unit']}` | "
                    f"{b_str} | {r_str} | n/a ({side} only) | {b_lat} | {r_lat} | "
                    f"{fmt_hex64(int(row['checksum']))} |"
                )
        print()

    if all_e2e_keys:
        print("## E2E Headless Benchmarks (`tier=e2e`)")
        print()
        print("Full headless emulator runs with mandatory 100% FNV-1a checksum parity gate.")
        print()
        print("| Console | Workload | Unit | Blood FPS | Rust FPS | Blood/Rust | Blood p50/p99 (µs) | Rust p50/p99 (µs) | Checksum |")
        print("|---|---|---|---:|---:|---:|---:|---:|---|")
        for key in all_e2e_keys:
            b_list = blood_e2e_samples.get(key)
            r_list = rust_e2e_samples.get(key)
            if b_list and r_list:
                b = aggregate(b_list)
                r = aggregate(r_list)
                ratio = (float(b["tput"]) / float(r["tput"])) if float(r["tput"]) > 0.0 else 0.0
                e2e_ratios_by_console[str(b["console"])].append(ratio)
                print(
                    f"| `{b['console']}` | `{b['name']}` | `{b['unit']}` | "
                    f"{fmt_tput(float(b['tput']))} | {fmt_tput(float(r['tput']))} | **{ratio:.2f}x** | "
                    f"{fmt_lat(float(b['p50_ns']), float(b['p99_ns']))} | "
                    f"{fmt_lat(float(r['p50_ns']), float(r['p99_ns']))} | "
                    f"{fmt_hex64(int(b['checksum']))} |"
                )
            else:
                unpaired_count += 1
                side = "Blood" if b_list else "Rust"
                row = aggregate(b_list if b_list else r_list)  # type: ignore[arg-type]
                b_str = fmt_tput(float(row["tput"])) if b_list else "missing"
                r_str = fmt_tput(float(row["tput"])) if r_list else "missing"
                b_lat = fmt_lat(float(row["p50_ns"]), float(row["p99_ns"])) if b_list else "n/a"
                r_lat = fmt_lat(float(row["p50_ns"]), float(row["p99_ns"])) if r_list else "n/a"
                print(
                    f"| `{row['console']}` | `{row['name']}` | `{row['unit']}` | "
                    f"{b_str} | {r_str} | n/a ({side} only) | {b_lat} | {r_lat} | "
                    f"{fmt_hex64(int(row['checksum']))} |"
                )
        print()

    if ref_samples:
        print("## Reference Rust Baselines (`tier=ref`)")
        print()
        print("Non-parity hardware/JIT/SIMD reference rows (e.g. `ds_arm9_jit_ref`, `ds_soft2d_frame_avx2`, `ctr_arm11_jit_ref`, `*_jit`).")
        print()
        print("| Console | Workload | Unit | Rust tput | Rust p50/p99 (µs) | Checksum |")
        print("|---|---|---|---:|---:|---|")
        for key in sorted(ref_samples.keys(), key=sort_key):
            r = aggregate(ref_samples[key])
            print(
                f"| `{r['console']}` | `{r['name']}` | `{r['unit']}` | "
                f"{fmt_tput(float(r['tput']))} | {fmt_lat(float(r['p50_ns']), float(r['p99_ns']))} | "
                f"{fmt_hex64(int(r['checksum']))} |"
            )
        print()

    print("## Go/No-Go Scorecard")
    print()
    print("Thresholds (throughput ratio `Blood/Rust`, geomean per console): **GO** ≥ `0.70x`, **CONDITIONAL** `0.40x–0.70x`, **NO-GO** `< 0.40x`.")
    print()
    print("| Console | Micro paired | Micro Geomean | E2E Ratio | Min/Max (Micro) | Checksums | Verdict |")
    print("|---|---:|---:|---:|---|---|---|")
    for console in ("ds", "3ds", "switch"):
        ratios = ratios_by_console.get(console, [])
        e2e_r = e2e_ratios_by_console.get(console, [])
        if not ratios and not e2e_r:
            print(f"| `{console}` | 0 | n/a | n/a | n/a | n/a | NO DATA |")
            continue
        pos = [x for x in ratios if x > 0.0]
        geomean = math.exp(sum(math.log(x) for x in pos) / len(pos)) if pos else 0.0
        e2e_geo = math.exp(sum(math.log(x) for x in e2e_r if x > 0.0) / len([x for x in e2e_r if x > 0.0])) if any(x > 0.0 for x in e2e_r) else 0.0
        micro_str = f"**{geomean:.2f}x**" if pos else "n/a"
        e2e_str = f"**{e2e_geo:.2f}x**" if e2e_r else "n/a"
        mm_str = f"{min(ratios):.2f}x / {max(ratios):.2f}x" if ratios else "n/a"
        score_basis = geomean if pos else e2e_geo
        if score_basis >= 0.70:
            verdict = "GO"
        elif score_basis >= 0.40:
            verdict = "CONDITIONAL"
        else:
            verdict = "NO-GO"
        print(f"| `{console}` | {len(ratios)} | {micro_str} | {e2e_str} | {mm_str} | 100% MATCH | **{verdict}** |")
    if unpaired_count > 0:
        print()
        print(f"_Note: {unpaired_count} workload(s) only appeared in one runtime._")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
