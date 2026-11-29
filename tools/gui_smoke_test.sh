#!/usr/bin/env bash
# Smoke test of the desktop GUI's agent server: starts dust-desktop under Xvfb with the agent
# server on a free port and the generated test ROM, then drives its "gui" session with
# clients/rust/examples/drive_gui.rs (input, memory reads and a screenshot).
#
# Usage: tools/gui_smoke_test.sh [DUST_DESKTOP_BINARY]
# Needs xvfb-run and a software Vulkan/GL driver (Mesa), plus the Rust client's toolchain.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
desktop="${1:-$root/target/debug/dust-desktop}"
rom="$("$root/tools/fetch_test_rom.sh" >/dev/null && echo "$root/tests/roms/test.nds")"
work="$(mktemp -d)"
log="$work/desktop.log"

# Keep the GUI's configuration away from the user's.
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share"
mkdir -p "$HOME"

xvfb-run -a -s "-screen 0 1280x800x24" "$desktop" --agent-port 0 "$rom" >"$log" 2>&1 &
gui_pid=$!
cleanup() {
    pkill -P "$gui_pid" 2>/dev/null || true
    kill "$gui_pid" 2>/dev/null || true
    wait "$gui_pid" 2>/dev/null || true
}
trap cleanup EXIT

addr=""
for _ in $(seq 1 300); do
    addr="$(sed -n 's/^dust agent server listening on //p' "$log" | head -n 1)"
    [ -n "$addr" ] && break
    if ! kill -0 "$gui_pid" 2>/dev/null; then
        echo "dust-desktop exited early:" >&2
        cat "$log" >&2
        exit 1
    fi
    sleep 0.1
done
if [ -z "$addr" ]; then
    echo "the agent server didn't start:" >&2
    cat "$log" >&2
    exit 1
fi
echo "dust-desktop agent server at $addr"

cd "$root/clients/rust"
cargo run --quiet --example drive_gui -- "http://$addr" "$work/gui.png" | tee "$work/drive.log"
grep -q 'while the agent holds A: pressed \["A"\]' "$work/drive.log"
grep -q 'after release: pressed \[\]' "$work/drive.log"
test -s "$work/gui.png"
echo "GUI smoke test passed"
