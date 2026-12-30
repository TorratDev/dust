#!/usr/bin/env bash
# Profile-guided optimization (PGO) build of `dust-core`'s perf_bench example.
#
# 1. Builds perf_bench with `-Cprofile-generate`, runs all synthetic workloads
#    (alu mem thumb dual idle) under the interpreter and, if the `jit` feature
#    exists, the JIT, then merges the raw profiles with rustc's llvm-profdata.
# 2. Rebuilds with `-Cprofile-use` and an LTO profile (`--profile ci` by default,
#    or `--profile release-fast`), printing the final binary path.
#
# Nothing in the source tree is modified; build/profile data stays in
# PGO_TARGET_DIR (default <repo>/target/pgo).
#
# Usage: tools/pgo.sh [--dry-run] [--profile ci|release-fast] [--frames N]
#
# Environment overrides:
#   PGO_TARGET_DIR  cargo target dir for all PGO builds (default: target/pgo)
#   PGO_PROFILE     final cargo profile: ci or release-fast (default: ci)
#   PGO_FRAMES      frames per workload/engine run (default: 20)
#   LLVM_PROFDATA   explicit path to llvm-profdata
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
target_dir="${PGO_TARGET_DIR:-$root/target/pgo}"
final_profile="${PGO_PROFILE:-ci}"
frames="${PGO_FRAMES:-20}"
dry_run=0

usage() {
    sed -n '2,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --dry-run) dry_run=1 ;;
        --profile) final_profile="${2:?--profile needs a value}"; shift ;;
        --profile=*) final_profile="${1#*=}" ;;
        --frames) frames="${2:?--frames needs a value}"; shift ;;
        --frames=*) frames="${1#*=}" ;;
        -h|--help) usage; exit 0 ;;
        *) echo "error: unknown argument: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done

if [[ "$final_profile" != "ci" && "$final_profile" != "release-fast" ]]; then
    echo "error: --profile must be 'ci' or 'release-fast' (got '$final_profile')" >&2
    exit 2
fi
if ! [[ "$frames" =~ ^[0-9]+$ ]] || (( frames == 0 )); then
    echo "error: --frames must be a positive integer (got '$frames')" >&2
    exit 2
fi

# Check that the profile exists in Cargo.toml, so a typo fails before building.
if ! grep -Eq "^\[profile\.${final_profile}\]" "$root/Cargo.toml"; then
    echo "error: Cargo.toml has no [profile.${final_profile}]" >&2
    exit 1
fi

cargo_profile_dir() {
    case "$1" in
        release) echo release ;;
        ci) echo ci ;;
        release-fast) echo release-fast ;;
        *) echo "$1" ;;
    esac
}

find_llvm_profdata() {
    if [[ -n "${LLVM_PROFDATA:-}" ]]; then
        if [[ ! -x "$LLVM_PROFDATA" ]]; then
            echo "error: LLVM_PROFDATA='$LLVM_PROFDATA' is not executable" >&2
            return 1
        fi
        echo "$LLVM_PROFDATA"
        return 0
    fi

    local sysroot host candidate
    sysroot="$(rustc --print sysroot 2>/dev/null || true)"
    host="$(rustc -vV 2>/dev/null | sed -n 's/^host: //p' || true)"
    if [[ -n "$sysroot" && -n "$host" ]]; then
        candidate="$sysroot/lib/rustlib/$host/bin/llvm-profdata"
        if [[ -x "$candidate" ]]; then
            echo "$candidate"
            return 0
        fi
    fi

    if command -v llvm-profdata >/dev/null 2>&1; then
        command -v llvm-profdata
        return 0
    fi

    # Versioned LLVM tools (e.g. llvm-profdata-18) from distro packages.
    local f
    for f in /usr/bin/llvm-profdata-* /usr/lib/llvm-*/bin/llvm-profdata; do
        if [[ -x "$f" ]]; then
            echo "$f"
            return 0
        fi
    done
    return 1
}

profdata="$(find_llvm_profdata || true)"
if [[ -z "$profdata" ]]; then
    if (( dry_run )); then
        echo "warning: llvm-profdata not found; dry run uses <llvm-profdata>" >&2
        profdata="<llvm-profdata>"
    else
        echo "error: llvm-profdata not found." >&2
        echo "  Install LLVM tools for rustc:  rustup component add llvm-tools-preview" >&2
        echo "  or set LLVM_PROFDATA=/path/to/llvm-profdata (must match rustc's LLVM)." >&2
        exit 1
    fi
fi

has_jit=0
if grep -Eq '^[[:space:]]*jit[[:space:]]*=' "$root/core/Cargo.toml"; then
    has_jit=1
fi
feature_args=()
if (( has_jit )); then
    feature_args=(--features jit)
fi
engines=(interp)
if (( has_jit )); then
    engines+=(jit)
fi
workloads=(alu mem thumb dual idle)

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/dust-pgo.XXXXXX")"
if (( ! dry_run )); then
    trap 'rm -rf "$work_dir"' EXIT
else
    rm -rf "$work_dir"
    work_dir="<tmpdir>"
fi
raw_dir="$work_dir/raw"
merged="$work_dir/merged.profdata"
# Keep on one filesystem with no whitespace issues; created only for real runs.
if (( ! dry_run )); then
    mkdir -p "$raw_dir" "$target_dir"
fi

run() {
    if (( dry_run )); then
        printf '+'
        printf ' %q' "$@"
        printf '\n'
    else
        "$@"
    fi
}

export CARGO_TARGET_DIR="$target_dir"

echo "==> Building instrumented perf_bench (profile-generate)"
gen_rustflags="${RUSTFLAGS:-} -Cprofile-generate=$raw_dir"
if (( dry_run )); then
    run env RUSTFLAGS="$gen_rustflags" cargo build --manifest-path "$root/Cargo.toml" \
        --release -p dust-core --example perf_bench "${feature_args[@]}"
else
    RUSTFLAGS="$gen_rustflags" cargo build --manifest-path "$root/Cargo.toml" \
        --release -p dust-core --example perf_bench "${feature_args[@]}"
fi

bench_bin="$target_dir/release/examples/perf_bench"
if (( ! dry_run )) && [[ ! -x "$bench_bin" ]]; then
    echo "error: built benchmark binary not found at $bench_bin" >&2
    exit 1
fi

echo "==> Running workloads (${engines[*]}; ${workloads[*]}; ${frames} frames each)"
for engine in "${engines[@]}"; do
    for workload in "${workloads[@]}"; do
        if (( dry_run )); then
            printf '+ LLVM_PROFILE_FILE=%q %q %q %q %q\n' \
                "$raw_dir/%p-%m.profraw" "$bench_bin" "$engine" "$frames" "$workload"
        else
            LLVM_PROFILE_FILE="$raw_dir/%p-%m.profraw" \
                "$bench_bin" "$engine" "$frames" "$workload"
        fi
    done
done

echo "==> Merging profiles with $profdata"
if (( dry_run )); then
    run "$profdata" merge -o "$merged" "$raw_dir" '*.profraw'
else
    mapfile -t raws < <(find "$raw_dir" -maxdepth 1 -name '*.profraw' -type f | sort)
    if (( ${#raws[@]} == 0 )); then
        echo "error: no .profraw files produced in $raw_dir" >&2
        echo "  Check that the benchmark runs succeeded and LLVM_PROFILE_FILE was writable." >&2
        exit 1
    fi
    "$profdata" merge -o "$merged" "${raws[@]}"
fi

echo "==> Building optimized binary with profile-use (--profile $final_profile)"
use_rustflags="${RUSTFLAGS:-} -Cprofile-use=$merged -Cllvm-args=-pgo-warn-missing-function"
if (( dry_run )); then
    run env RUSTFLAGS="$use_rustflags" cargo build --manifest-path "$root/Cargo.toml" \
        --profile "$final_profile" -p dust-core --example perf_bench "${feature_args[@]}"
else
    RUSTFLAGS="$use_rustflags" cargo build --manifest-path "$root/Cargo.toml" \
        --profile "$final_profile" -p dust-core --example perf_bench "${feature_args[@]}"
fi

final_bin="$target_dir/$(cargo_profile_dir "$final_profile")/examples/perf_bench"
echo "PGO binary: $final_bin"
