#!/usr/bin/env bash
# Runs `core/examples/headless_validate` on .nds ROMs to smoke-test that they
# boot and render without panics.
#
# Usage: tools/validate_roms.sh [rom.nds ...]
#
# With no arguments, checks tests/roms/*.nds and /tmp/opencode/live-homebrew_ds*.nds.
# Environment:
#   VALIDATE_FRAMES  frames to emulate per ROM (default: 300)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
frames="${VALIDATE_FRAMES:-300}"
example="$root/render/soft-2d/examples/headless_validate.rs"
if [[ ! -f "$example" ]]; then
    example="$root/core/examples/headless_validate.rs"
fi

roms=()
if [[ $# -gt 0 ]]; then
    roms=("$@")
else
    shopt -s nullglob
    for rom in "$root"/tests/roms/*.nds /tmp/opencode/live-homebrew_ds*.nds; do
        roms+=("$rom")
    done
    shopt -u nullglob
fi

if (( ${#roms[@]} == 0 )); then
    echo "no .nds ROMs given or found in tests/roms/ or /tmp/opencode/live-homebrew_ds*.nds"
    echo "pass one or more ROM paths: tools/validate_roms.sh path/to/rom.nds"
    exit 0
fi

if [[ ! -f "$example" ]]; then
    echo "headless_validate example not found at $example" >&2
    exit 1
fi

if [[ "$example" == *render/soft-2d* ]]; then
    if ! cargo build --manifest-path "$root/Cargo.toml" --release -p dust-soft-2d \
        --features jit --example headless_validate; then
        echo "error: failed to build headless_validate" >&2
        exit 1
    fi
else
    if ! cargo build --manifest-path "$root/Cargo.toml" --release -p dust-core \
        --features jit --example headless_validate; then
        echo "error: failed to build headless_validate" >&2
        exit 1
    fi
fi
bin="$root/target/release/examples/headless_validate"

failed=0
for rom in "${roms[@]}"; do
    if [[ ! -f "$rom" ]]; then
        echo "error: ROM not found: $rom" >&2
        failed=1
        continue
    fi
    echo "==> Validating $rom ($frames frames)"
    if ! out_interp="$("$bin" "$rom" "$frames" interp)"; then
        echo "error: interpreter validation failed for $rom" >&2
        failed=1
        continue
    fi
    if ! out_jit="$("$bin" "$rom" "$frames" jit)"; then
        echo "error: JIT validation failed for $rom" >&2
        failed=1
        continue
    fi
    printf '%s\n' "$out_interp" "$out_jit"
    hash_interp="$(sed -n 's/.*fb_hash=\([0-9a-f]*\).*/\1/p' <<<"$out_interp")"
    hash_jit="$(sed -n 's/.*fb_hash=\([0-9a-f]*\).*/\1/p' <<<"$out_jit")"
    if [[ -n "$hash_interp" && "$hash_interp" != "$hash_jit" ]]; then
        echo "error: framebuffer hash mismatch between interpreter and JIT for $rom" >&2
        failed=1
    fi
done
exit "$failed"
