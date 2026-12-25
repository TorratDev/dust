#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

if [[ -d "$HOME/.blood/bin" ]]; then
    export PATH="$HOME/.blood/bin:$PATH"
fi

command -v blood >/dev/null 2>&1 || {
    echo "ERROR: 'blood' compiler not found on PATH (expected ~/.blood/bin/blood)." >&2
    exit 1
}
command -v cargo >/dev/null 2>&1 || {
    echo "ERROR: 'cargo' not found on PATH." >&2
    exit 1
}
command -v python3 >/dev/null 2>&1 || {
    echo "ERROR: 'python3' not found on PATH." >&2
    exit 1
}

BLOOD_BIN="$SCRIPT_DIR/target/dust-blood-switch"
RUST_BIN="$SCRIPT_DIR/rust-bench/target/release/dust-rust-bench"

echo "==> Versions"
echo "blood: $(blood --version)"
echo "rustc: $(rustc --version)"
echo "cargo: $(cargo --version)"
echo "host:  $(uname -srm)"

echo ""
echo "==> Building Blood experiment (release)"
mkdir -p "$SCRIPT_DIR/target"
(cd "$SCRIPT_DIR" && blood build -o target/dust-blood-switch)

echo ""
echo "==> Building Rust benchmark (release)"
cargo build --release --manifest-path "$SCRIPT_DIR/rust-bench/Cargo.toml"

echo ""
echo "==> Running Blood correctness check (--verify)"
"$BLOOD_BIN" --verify

echo ""
echo "==> Running benchmarks (side-by-side)"
BLOOD_OUT="$("$BLOOD_BIN")"
RUST_OUT="$("$RUST_BIN")"

echo "--- Blood raw ---"
echo "$BLOOD_OUT"
echo "--- Rust raw ---"
echo "$RUST_OUT"

BLOOD_SIZE=$(stat -c%s "$BLOOD_BIN")
RUST_SIZE=$(stat -c%s "$RUST_BIN")

echo ""
echo "==> Verifying FNV-1a checksums and printing comparison table"
python3 - "$BLOOD_OUT" "$RUST_OUT" "$BLOOD_SIZE" "$RUST_SIZE" <<'PY'
import sys

blood_out, rust_out, blood_size_s, rust_size_s = sys.argv[1:5]
blood_size = int(blood_size_s)
rust_size = int(rust_size_s)

def parse(text):
    res = {}
    for line in text.splitlines():
        parts = line.strip().split()
        if len(parts) >= 5 and parts[0] == "BENCH":
            name = parts[1]
            kv = {}
            for p in parts[2:]:
                k, v = p.split("=", 1)
                kv[k] = int(v)
            res[name] = kv
    return res

b = parse(blood_out)
r = parse(rust_out)

workloads = [
    ("arm64_interp", "MIPS"),
    ("arm64_jit_exec", "MIPS"),
    ("arm64_jit_compile_500", "blk/s"),
    ("nce_scan", "Mword/s"),
    ("maxwell_shader", "sh/s"),
]

mismatch = False
print(f"{'Workload':<24} {'Blood ms':>10} {'Rust ms':>10} {'Blood/Rust':>11} {'Throughput (Blood vs Rust)':>32} {'Checksum':>10}")
print("-" * 103)

for name, unit in workloads:
    if name not in b or name not in r:
        print(f"MISSING workload: {name}", file=sys.stderr)
        sys.exit(1)
    b_ns = b[name]["ns"]
    r_ns = r[name]["ns"]
    b_ops = b[name]["ops"]
    r_ops = r[name]["ops"]
    b_sum = b[name]["checksum"]
    r_sum = r[name]["checksum"]

    ok = (b_sum == r_sum) and (b_ops == r_ops)
    if not ok:
        mismatch = True
        status = "MISMATCH"
    else:
        status = "OK"

    b_ms = b_ns / 1e6
    r_ms = r_ns / 1e6
    # >1.0x means Blood is faster than Rust (Rust time / Blood time)
    ratio = (r_ns / b_ns) if b_ns > 0 else float("inf")

    b_sec = b_ns / 1e9
    r_sec = r_ns / 1e9
    if unit in ("MIPS", "Mword/s"):
        b_tp = f"{(b_ops / 1e6) / b_sec:.1f}"
        r_tp = f"{(r_ops / 1e6) / r_sec:.1f}"
    else:
        b_tp = f"{b_ops / b_sec:.0f}"
        r_tp = f"{r_ops / r_sec:.0f}"
    tp_str = f"{b_tp} vs {r_tp} {unit}"

    print(f"{name:<24} {b_ms:>10.2f} {r_ms:>10.2f} {ratio:>10.2f}x {tp_str:>32} {status:>10}")
    if not ok:
        print(f"  ERROR {name}: blood(ops={b_ops}, sum={b_sum}) != rust(ops={r_ops}, sum={r_sum})", file=sys.stderr)

print("-" * 103)
print(f"Binary size (unstripped): Blood={blood_size:,} bytes ({blood_size/1024:.1f} KiB) | Rust={rust_size:,} bytes ({rust_size/1024:.1f} KiB) | Ratio={rust_size/blood_size:.2f}x")
print("Note: Blood/Rust > 1.00x means Blood was faster; < 1.00x means Rust was faster.")

if mismatch:
    sys.exit(2)
PY
