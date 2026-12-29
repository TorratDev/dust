#!/usr/bin/env python3
"""Self-contained stdio + AF_UNIX smoke test for dust_desktop_control."""

import json
import os
import socket
import subprocess
import sys
import tempfile
import time


def send(writer, i, method, params=None, reader=None):
    req = {"jsonrpc": "2.0", "id": i, "method": method}
    if params is not None:
        req["params"] = params
    writer.write((json.dumps(req) + "\n").encode())
    writer.flush()
    line = (reader or writer).readline()
    if not line:
        raise AssertionError(f"no response for {method}")
    reply = json.loads(line)
    assert reply["jsonrpc"] == "2.0" and reply["id"] == i, reply
    return reply


def wait_connect(path, proc, timeout=5.0):
    end = time.time() + timeout
    while time.time() < end:
        if os.path.exists(path):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s.connect(path)
                return s
            except OSError:
                s.close()
        if proc.poll() is not None:
            raise AssertionError(f"daemon exited early: {proc.returncode} {proc.stderr.read()}")
        time.sleep(0.02)
    raise AssertionError("socket did not become ready")


def smoke_stdio(binary, rom, tmpdir):
    state_path = os.path.join(tmpdir, "state.bin")
    proc = subprocess.Popen(
        [binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        writer = proc.stdin
        reader = proc.stdout
        r = send(writer, 1, "status", reader=reader)
        assert r["result"]["loaded"] is False, r
        r = send(writer, 2, "load_rom", {"path": rom}, reader=reader)
        assert r["result"]["loaded"] is True, r
        r = send(writer, 3, "run_frames", {"frames": 2}, reader=reader)
        assert r["result"]["frames"] == 2, r
        r = send(writer, 4, "set_input", {
            "buttons": ["A", "START"], "lx": -1000, "ly": 2000,
            "touch_down": True, "touch_x": 128, "touch_y": 96,
        }, reader=reader)
        assert r["result"]["frames"] == 2, r
        r = send(writer, 5, "run_frames", {"frames": 1}, reader=reader)
        assert r["result"]["frames"] == 3, r
        audio = send(writer, 6, "audio_hash", reader=reader)["result"]
        assert audio["samples"] > 0 and len(audio["hash"]) == 16, audio
        samples = send(writer, 7, "audio_samples", reader=reader)["result"]
        assert samples["count"] == audio["samples"], samples["count"]
        fb = send(writer, 8, "fb_hash", reader=reader)["result"]
        assert fb["width"] == 256 and fb["height"] == 384, fb
        saved = send(writer, 9, "save_state", {"path": state_path}, reader=reader)["result"]
        assert saved["bytes"] == os.path.getsize(state_path), saved
        r = send(writer, 10, "run_frames", {"frames": 2}, reader=reader)
        assert r["result"]["frames"] == 5, r
        r = send(writer, 11, "load_state", {"path": state_path}, reader=reader)
        assert r["result"]["frames"] == 3, r
        r = send(writer, 12, "reset", reader=reader)
        assert r["result"]["frames"] == 0 and r["result"]["loaded"] is True, r
        r = send(writer, 13, "quit", reader=reader)
        assert r["result"]["running"] is False, r
        writer.close()
        assert proc.wait(timeout=10) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def smoke_socket(binary, rom, tmpdir, use_env):
    sock_path = os.path.join(tmpdir, "env.sock" if use_env else "flag.sock")
    env = os.environ.copy()
    args = [binary]
    if use_env:
        env["DUST_CONTROL_SOCKET"] = sock_path
    else:
        args += ["--socket", sock_path]
    proc = subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        s = wait_connect(sock_path, proc)
        f = s.makefile("rwb", buffering=0)
        r = send(f, 1, "load_rom", {"path": rom})
        assert r["result"]["loaded"] is True, r
        req = (json.dumps({
            "jsonrpc": "2.0", "id": 2, "method": "run_frames", "params": {"frames": 2},
        }) + "\n").encode()
        f.write(req[:10])
        f.flush()
        time.sleep(0.02)
        f.write(req[10:])
        f.flush()
        assert json.loads(f.readline())["result"]["frames"] == 2
        batch = (
            json.dumps({"jsonrpc": "2.0", "id": 3, "method": "audio_hash"}) + "\n"
            + json.dumps({"jsonrpc": "2.0", "id": 4, "method": "fb_hash"}) + "\n"
        ).encode()
        f.write(batch)
        f.flush()
        r3 = json.loads(f.readline())
        r4 = json.loads(f.readline())
        assert r3["id"] == 3 and r3["result"]["samples"] > 0, r3
        assert r4["id"] == 4 and r4["result"]["width"] == 256, r4
        saved = send(f, 5, "save_state")["result"]
        r = send(f, 6, "load_state", {"base64": saved["base64"]})
        assert r["result"]["frames"] == 2, r
        f.close()
        s.close()

        s2 = wait_connect(sock_path, proc)
        f2 = s2.makefile("rwb", buffering=0)
        r = send(f2, 7, "status")
        assert r["result"]["frames"] == 2, r
        r = send(f2, 8, "quit")
        assert r["result"]["running"] is False, r
        f2.close()
        s2.close()
        assert proc.wait(timeout=10) == 0
        assert not os.path.exists(sock_path), "socket file was not removed"
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def main():
    if len(sys.argv) != 3:
        print("usage: smoke.py <dust_desktop_control> <rom.nds>", file=sys.stderr)
        return 2
    binary, rom = sys.argv[1], sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="dust_control_smoke_") as tmpdir:
        smoke_stdio(binary, rom, tmpdir)
        print("stdio smoke ok")
        smoke_socket(binary, rom, tmpdir, False)
        print("socket flag smoke ok")
        smoke_socket(binary, rom, tmpdir, True)
        print("socket env smoke ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
