#!/usr/bin/env bash
# Comparativa de rendimiento del frontend desktop Blood (SDL2) frente al
# frontend desktop Rust y los benchmarks headless de ambos cores.
set -euo pipefail

CALLER_PWD="$PWD"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$ROOT/../.." && pwd)"
if [[ -n "${BLOOD_026_BIN:-}" && "$BLOOD_026_BIN" != /* ]]; then
    BLOOD_026_BIN="$CALLER_PWD/$BLOOD_026_BIN"
fi
cd "$ROOT"

BLOOD_TOOLCHAIN="${BLOOD_TOOLCHAIN:-local}"
export BLOOD_TOOLCHAIN

FRAMES=30
RUNS=3
ROM_HOMEBREW=0
ROM_PATH=""
WITH_RUST=0
if [[ "${BENCH_WITH_RUST:-0}" == "1" ]]; then
    WITH_RUST=1
fi
DUMMY_SDL=0

BLOOD_DESKTOP_BIN="${DUST_BLOOD_DESKTOP_BIN:-$ROOT/target/dust-blood-desktop}"
BLOOD_HEADLESS_BIN="${DUST_BLOOD_BENCH_BIN:-$ROOT/target/dust-blood-bench}"
RUST_HEADLESS_BIN="${DUST_RUST_BENCH_BIN:-$ROOT/rust-bench/target/release/dust-rust-bench}"
RUST_DESKTOP_BIN="${DUST_RUST_DESKTOP_BIN:-$REPO_ROOT/target/release/dust-desktop}"
BLOOD_CORE_LIB="${DUST_BLOOD_CORE_LIB:-$ROOT/target/libdust_blood_core.so}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --rom)
            ROM_PATH="$2"
            shift 2
            ;;
        --rom-homebrew)
            ROM_HOMEBREW=1
            shift
            ;;
        --frames)
            FRAMES="$2"
            shift 2
            ;;
        --runs)
            RUNS="$2"
            shift 2
            ;;
        --with-rust)
            WITH_RUST=1
            shift
            ;;
        --skip-rust-desktop)
            WITH_RUST=0
            shift
            ;;
        --dummy-sdl)
            DUMMY_SDL=1
            shift
            ;;
        -h|--help)
            echo "usage: bench_desktop.sh [--rom <path> | --rom-homebrew] [--frames N] [--runs R] [--with-rust] [--skip-rust-desktop] [--dummy-sdl]"
            echo
            echo "  Default is Blood-only (blood_desktop + blood_headless)."
            echo "  --with-rust            Also run prebuilt legacy Rust desktop/headless/C ABI comparison"
            echo "                         (also BENCH_WITH_RUST=1). Does not build Rust; requires"
            echo "                         executable DUST_RUST_DESKTOP_BIN / DUST_RUST_BENCH_BIN"
            echo "                         (or default prebuilt paths)."
            echo "  --skip-rust-desktop    Alias for the Blood-only default (skip all Rust backends)."
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            exit 1
            ;;
    esac
done

if [[ -z "$ROM_PATH" && "$ROM_HOMEBREW" -eq 0 ]]; then
    echo "error: pass --rom <path> or --rom-homebrew" >&2
    exit 1
fi
if [[ "$RUNS" -lt 1 || "$FRAMES" -lt 1 ]]; then
    echo "error: --frames and --runs must be >= 1" >&2
    exit 1
fi

if [[ "$WITH_RUST" -eq 1 ]]; then
    missing=""
    [[ -x "$RUST_DESKTOP_BIN" ]] || missing+=" $RUST_DESKTOP_BIN (DUST_RUST_DESKTOP_BIN)"
    [[ -x "$RUST_HEADLESS_BIN" ]] || missing+=" $RUST_HEADLESS_BIN (DUST_RUST_BENCH_BIN)"
    if [[ -n "$missing" ]]; then
        echo "error: --with-rust/BENCH_WITH_RUST=1 requires prebuilt Rust binaries (this script does not build them):$missing" >&2
        echo "       build them first or use --skip-rust-desktop for Blood-only." >&2
        exit 1
    fi
fi

canonicalize_path() {
    local path="$1" out dir base physical target link cur count
    [[ -n "$path" ]] || return 1
    if out="$(readlink -f -- "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
        printf '%s\n' "$out"
        return 0
    fi
    if command -v realpath >/dev/null 2>&1; then
        if out="$(realpath -- "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
            printf '%s\n' "$out"
            return 0
        fi
    fi
    if command -v python3 >/dev/null 2>&1; then
        if out="$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$path" 2>/dev/null)" && [[ -n "$out" ]]; then
            printf '%s\n' "$out"
            return 0
        fi
    fi
    # Portable fallback: physical parent dirs plus symlink-chain resolution.
    case "$path" in
        /*) cur="$path" ;;
        *) cur="$PWD/$path" ;;
    esac
    while [[ "$cur" == */ && "$cur" != "/" ]]; do
        cur="${cur%/}"
    done
    [[ -n "$cur" ]] || cur="/"
    count=0
    while [[ "$count" -lt 40 ]]; do
        count=$((count + 1))
        if [[ "$cur" == "/" ]]; then
            printf '/\n'
            return 0
        fi
        dir="$(dirname -- "$cur")" || return 1
        base="$(basename -- "$cur")" || return 1
        if [[ "$base" == "." ]]; then
            cur="$dir"
            while [[ "$cur" == */ && "$cur" != "/" ]]; do
                cur="${cur%/}"
            done
            continue
        fi
        if ! physical="$(cd -P -- "$dir" 2>/dev/null && pwd -P)"; then
            return 1
        fi
        [[ -n "$physical" ]] || physical="/"
        if [[ "$base" == ".." ]]; then
            if [[ "$physical" == "/" ]]; then
                cur="/"
            else
                cur="$(dirname -- "$physical")" || return 1
            fi
            continue
        fi
        if [[ "$physical" == "/" ]]; then
            cur="/$base"
        else
            cur="$physical/$base"
        fi
        if [[ -L "$cur" ]]; then
            target=""
            if command -v readlink >/dev/null 2>&1; then
                target="$(readlink "$cur" 2>/dev/null)" || target=""
            fi
            if [[ -z "$target" ]]; then
                link="$(ls -ld "$cur" 2>/dev/null)" || link=""
                case "$link" in
                    l*' -> '*) target="${link##* -> }" ;;
                esac
            fi
            [[ -n "$target" ]] || return 1
            case "$target" in
                /*) cur="$target" ;;
                *) cur="$physical/$target" ;;
            esac
            while [[ "$cur" == */ && "$cur" != "/" ]]; do
                cur="${cur%/}"
            done
            continue
        fi
        printf '%s\n' "$cur"
        return 0
    done
    return 1
}

LOCAL_BLOOD_026="/tmp/opencode/bloodtc/.toolchain/0.0.26/blood"
LOCAL_STD_STORE_026="/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store"
LOCAL_BLOOD_026_CANON="$(canonicalize_path "$LOCAL_BLOOD_026" 2>/dev/null || true)"
[[ -n "$LOCAL_BLOOD_026_CANON" ]] || LOCAL_BLOOD_026_CANON="$LOCAL_BLOOD_026"
LOCAL_STD_STORE_026_CANON="$(canonicalize_path "$LOCAL_STD_STORE_026" 2>/dev/null || true)"
[[ -n "$LOCAL_STD_STORE_026_CANON" ]] || LOCAL_STD_STORE_026_CANON="$LOCAL_STD_STORE_026"

BLOOD_026=""
FOUND_BLOOD_VERSIONS=()
for candidate in \
    "${BLOOD_026_BIN:-}" \
    "$(command -v blood 2>/dev/null || true)" \
    "$LOCAL_BLOOD_026" \
    "${HOME:-}/.blood/bin/blood"; do
    [[ -n "$candidate" && -x "$candidate" ]] || continue
    candidate="$(canonicalize_path "$candidate")" || continue
    [[ -n "$candidate" && -x "$candidate" ]] || continue
    version="$("$candidate" --version 2>&1 | head -n 1 || true)"
    if [[ "$version" =~ ^blood[[:space:]]+0\.0\.26([[:space:]]|$) ]]; then
        BLOOD_026="$candidate"
        break
    fi
    FOUND_BLOOD_VERSIONS+=("$candidate: ${version:-<no version output>}")
done
if [[ -z "$BLOOD_026" ]]; then
    if [[ ${#FOUND_BLOOD_VERSIONS[@]} -gt 0 ]]; then
        found_list="$(printf '%s; ' "${FOUND_BLOOD_VERSIONS[@]}")"
        found_list="${found_list%; }"
        echo "error: Blood 0.0.26 required (found $found_list); set BLOOD_026_BIN or install Blood 0.0.26" >&2
    else
        echo "error: Blood 0.0.26 not found (set BLOOD_026_BIN or add Blood 0.0.26 to PATH)" >&2
    fi
    exit 1
fi
if [[ "$BLOOD_026" == "$LOCAL_BLOOD_026_CANON" ]]; then
    export BLOOD_STD_STORE="${BLOOD_STD_STORE:-$LOCAL_STD_STORE_026_CANON}"
fi
export PATH="$(dirname "$BLOOD_026"):$PATH"
export BLOOD_026_BIN="$BLOOD_026"
BLOOD_BIN="$BLOOD_026"

echo "==> Building Blood desktop frontend (release --opt 3 --lto full)..."
BLOOD_CPU=x86-64-v3 "$BLOOD_BIN" build dust_desktop.main --release --opt 3 --lto full -o "$BLOOD_DESKTOP_BIN"
if [[ ! -x "$BLOOD_HEADLESS_BIN" ]]; then
    BLOOD_CPU=x86-64-v3 "$BLOOD_BIN" build dust_bench_cli.main --release --opt 3 --lto full -o "$BLOOD_HEADLESS_BIN"
fi
if [[ "$WITH_RUST" -eq 1 && -x "$RUST_DESKTOP_BIN" && ! -f "$BLOOD_CORE_LIB" ]]; then
    "$BLOOD_BIN" build dust_cabi --release --opt 3 --lto full --emit cdylib -o "$BLOOD_CORE_LIB"
fi

ROMS=()
if [[ "$ROM_HOMEBREW" -eq 1 ]]; then
    for r in homebrew_ds.nds homebrew_ds_bg4.nds homebrew_ds_obj.nds homebrew_ds_affine.nds homebrew_ds_3d.nds; do
        if [[ -f "target/roms/$r" ]]; then
            ROMS+=("target/roms/$r")
        fi
    done
    if [[ ${#ROMS[@]} -eq 0 ]]; then
        echo "error: no homebrew ROMs in target/roms (run tools/gen_homebrew_roms.py)" >&2
        exit 1
    fi
else
    ROMS+=("$ROM_PATH")
fi

SDL_PREFIX=()
if [[ "$DUMMY_SDL" -eq 1 ]]; then
    SDL_PREFIX=(env SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy)
elif [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]]; then
    SDL_PREFIX=(env SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy)
fi

TMPDIR_BENCH="$(mktemp -d "${TMPDIR:-/tmp}/dust-desktop-bench.XXXXXX")"
trap 'rm -rf "$TMPDIR_BENCH"' EXIT
RESULTS="$TMPDIR_BENCH/results.tsv"
: > "$RESULTS"

run_backend() {
    local backend="$1"
    local rom="$2"
    local run="$3"
    local out="$TMPDIR_BENCH/out.txt"
    : > "$out"
    set +e
    case "$backend" in
        blood_desktop)
            ${SDL_PREFIX[@]+"${SDL_PREFIX[@]}"} "$BLOOD_DESKTOP_BIN" --rom "$rom" --bench-frames "$FRAMES" --no-audio --no-vsync >"$out" 2>&1
            ;;
        blood_headless)
            "$BLOOD_HEADLESS_BIN" --rom "$rom" --frames "$FRAMES" >"$out" 2>&1
            ;;
        rust_desktop)
            "$RUST_DESKTOP_BIN" --bench-frames "$FRAMES" "$rom" >"$out" 2>&1
            ;;
        rust_desktop_blood)
            DUST_BLOOD_CORE_LIB="$BLOOD_CORE_LIB" DUST_BACKEND=blood "$RUST_DESKTOP_BIN" --bench-frames "$FRAMES" "$rom" >"$out" 2>&1
            ;;
        rust_headless)
            "$RUST_HEADLESS_BIN" --rom "$rom" --frames "$FRAMES" >"$out" 2>&1
            ;;
    esac
    local rc=$?
    set -e
    local line=""
    if [[ "$backend" == *_headless ]]; then
        local bench_line rom_line
        bench_line="$(grep -m1 '^BENCH ' "$out" || true)"
        rom_line="$(grep -m1 '^ROM_RESULT ' "$out" || true)"
        line="${bench_line} ${rom_line}"
    else
        line="$(grep -m1 '^DESKTOP_BENCH ' "$out" || true)"
    fi
    if [[ $rc -ne 0 || -z "$line" ]]; then
        line="FAILED rc=$rc $(tail -n 1 "$out" | tr '\t' ' ')"
    fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$backend" "$rom" "$run" "$rc" "$line" >> "$RESULTS"
}

for run in $(seq 1 "$RUNS"); do
    for rom in "${ROMS[@]}"; do
        run_backend blood_desktop "$rom" "$run"
        if [[ -x "$BLOOD_HEADLESS_BIN" ]]; then
            run_backend blood_headless "$rom" "$run"
        fi
        if [[ "$WITH_RUST" -eq 1 && -x "$RUST_DESKTOP_BIN" ]]; then
            run_backend rust_desktop "$rom" "$run"
            if [[ -f "$BLOOD_CORE_LIB" ]]; then
                run_backend rust_desktop_blood "$rom" "$run"
            fi
        fi
        if [[ "$WITH_RUST" -eq 1 && -x "$RUST_HEADLESS_BIN" ]]; then
            run_backend rust_headless "$rom" "$run"
        fi
    done
done

python3 - "$RESULTS" "$FRAMES" <<'PYEOF'
import statistics, sys, re
path, frames = sys.argv[1], sys.argv[2]

def kv(line):
    out = {}
    for tok in line.split():
        if '=' in tok:
            k, v = tok.split('=', 1)
            out[k] = v
    return out

rows = {}
order = []
with open(path) as f:
    for line in f:
        parts = line.rstrip('\n').split('\t')
        if len(parts) != 5:
            continue
        backend, rom, run, rc, text = parts
        key = (backend, rom)
        if key not in rows:
            rows[key] = []
            order.append(key)
        rows[key].append((int(rc), text))

print()
print("| ROM | Backend | frames | emu ms/f | present ms/f | wall ms/f | p50 ms | p99 ms | FPS | fb_hash | status |")
print("|---|---|---:|---:|---:|---:|---:|---:|---:|---|---|")
for backend, rom in order:
    entries = rows[(backend, rom)]
    emu_ms, present_ms, wall_ms, p50_ms, p99_ms, hashes, fps_vals = [], [], [], [], [], set(), []
    ok = True
    for rc, text in entries:
        if rc != 0 or text.startswith('FAILED'):
            ok = False
            continue
        d = kv(text)
        if 'emu_ms_per_frame' in d:
            emu_ms.append(float(d['emu_ms_per_frame']))
        if 'present_ms_per_frame' in d:
            present_ms.append(float(d['present_ms_per_frame']))
        if 'wall_ms_per_frame' in d:
            wall_ms.append(float(d['wall_ms_per_frame']))
        elif 'ms_per_frame' in d:
            wall_ms.append(float(d['ms_per_frame']))
        if 'emu_p50_ns' in d:
            p50_ms.append(float(d['emu_p50_ns']) / 1e6)
        elif 'p50_ns' in d:
            p50_ms.append(float(d['p50_ns']) / 1e6)
        if 'emu_p99_ns' in d:
            p99_ms.append(float(d['emu_p99_ns']) / 1e6)
        elif 'p99_ns' in d:
            p99_ms.append(float(d['p99_ns']) / 1e6)
        if 'fb_hash' in d:
            hashes.add(d['fb_hash'])
        if text.startswith('BENCH '):
            if 'fps' in d:
                fps_vals.append(float(d['fps']))
        elif wall_ms:
            fps_vals.append(1000.0 / wall_ms[-1])
    if not ok or not wall_ms:
        print(f"| `{rom}` | {backend} | {frames} | - | - | - | - | - | - | - | FAIL |")
        continue
    med = lambda xs: statistics.median(xs) if xs else None
    m_emu = med(emu_ms)
    m_present = med(present_ms)
    m_wall = med(wall_ms)
    m_p50 = med(p50_ms)
    m_p99 = med(p99_ms)
    fps = 1000.0 / m_wall if m_wall else 0.0
    fb = ','.join(sorted(hashes)) if hashes else '-'
    fmt = lambda v: f"{v:.3f}" if v is not None else "-"
    print(f"| `{rom}` | {backend} | {frames} | {fmt(m_emu)} | {fmt(m_present)} | {fmt(m_wall)} | {fmt(m_p50)} | {fmt(m_p99)} | {fps:.2f} | `{fb}` | OK |")
PYEOF
