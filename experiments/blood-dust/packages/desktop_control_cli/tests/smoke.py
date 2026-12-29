#!/usr/bin/env python3
"""End-to-end smoke test for dust_desktop_control_cli against dust_desktop_control."""

import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import time


def run_cli(cli, args, env=None, expect_ok=True):
    proc = subprocess.run(
        [cli] + args,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=15,
    )
    if expect_ok and proc.returncode != 0:
        raise AssertionError(
            f"CLI failed ({proc.returncode}) for {args}: stdout={proc.stdout!r} stderr={proc.stderr!r}"
        )
    return proc


def cli_json(cli, args, env=None):
    proc = run_cli(cli, args, env=env)
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise AssertionError(f"CLI stdout is not JSON for {args}: {proc.stdout!r}") from exc


def cli_rpc_error(cli, args, env=None):
    proc = run_cli(cli, args, env=env, expect_ok=False)
    if proc.returncode == 0:
        raise AssertionError(f"expected nonzero exit for {args}: {proc.stdout!r}")
    try:
        reply = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise AssertionError(f"CLI error stdout is not JSON for {args}: {proc.stdout!r}") from exc
    assert "error" in reply, reply
    assert isinstance(reply["error"].get("code"), int), reply
    assert isinstance(reply["error"].get("message"), str), reply
    return reply["error"]


def cli_usage_error(cli, args, env=None, needle="error:"):
    proc = run_cli(cli, args, env=env, expect_ok=False)
    if proc.returncode == 0:
        raise AssertionError(f"expected nonzero exit for {args}: {proc.stdout!r}")
    assert needle in proc.stderr, (args, proc.stdout, proc.stderr)
    return proc.stderr


def wait_socket(path, proc, timeout=5.0):
    end = time.time() + timeout
    while time.time() < end:
        if os.path.exists(path):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s.connect(path)
                return
            except OSError:
                pass
            finally:
                s.close()
        if proc.poll() is not None:
            raise AssertionError(
                f"daemon exited early: {proc.returncode} {proc.stderr.read()}"
            )
        time.sleep(0.02)
    raise AssertionError("socket did not become ready")


def wait_http(port, proc, timeout=5.0):
    end = time.time() + timeout
    while time.time() < end:
        if proc.poll() is not None:
            raise AssertionError(
                f"http daemon exited early: {proc.returncode} {proc.stderr.read()}"
            )
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=1)
        try:
            conn.request("GET", "/health")
            resp = conn.getresponse()
            resp.read()
            if resp.status == 200:
                return
        except OSError:
            pass
        finally:
            conn.close()
        time.sleep(0.02)
    raise AssertionError("HTTP daemon did not become ready")


def free_port():
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


def check_global_cli(cli, base_env):
    ver = run_cli(cli, ["--version"], env=base_env)
    assert ver.stdout.strip() == "dust_desktop_control_cli 0.1.0", ver.stdout
    help_proc = run_cli(cli, ["--help"], env=base_env)
    for needle in ("--socket", "--http", "load-rom", "memory-write", "disasm", "quit"):
        assert needle in help_proc.stdout, needle
    cli_usage_error(cli, ["status"], env=base_env, needle="missing transport")
    cli_usage_error(cli, ["--socket", "/tmp/does-not-exist.sock", "--bogus", "status"], env=base_env, needle="unknown option")
    cli_usage_error(cli, ["--socket", "/tmp/does-not-exist.sock", "bogus"], env=base_env, needle="unknown command")
    cli_usage_error(cli, ["--http", "0", "status"], env=base_env, needle="invalid --http port")
    cli_usage_error(
        cli, ["--socket", "/tmp/x.sock", "--http", "8080", "status"], env=base_env, needle="cannot be combined"
    )
    conn_err = run_cli(
        cli, ["--socket", "/tmp/dust-no-such-socket.sock", "status"], env=base_env, expect_ok=False
    )
    assert conn_err.returncode != 0 and "error:" in conn_err.stderr, conn_err.stderr
    unused_port = free_port()
    http_err = run_cli(
        cli, ["--http", str(unused_port), "status"], env=base_env, expect_ok=False
    )
    assert http_err.returncode != 0 and "error:" in http_err.stderr, http_err.stderr
    print("global CLI checks ok")


def smoke_socket(cli, daemon, rom, tmpdir, use_env):
    sock = os.path.join(tmpdir, "env.sock" if use_env else "flag.sock")
    daemon_proc = subprocess.Popen(
        [daemon, "--socket", sock], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    env = os.environ.copy()
    env.pop("DUST_CONTROL_SOCKET", None)
    if use_env:
        env["DUST_CONTROL_SOCKET"] = sock
        prefix = []
    else:
        prefix = ["--socket", sock]
    try:
        wait_socket(sock, daemon_proc)

        def run(*args):
            return prefix + list(args)

        raw = run_cli(cli, run("--json", "status"), env=env)
        assert "\n" not in raw.stdout.strip(), raw.stdout
        r = json.loads(raw.stdout)
        assert r["loaded"] is False and r["running"] is True, r
        pretty = run_cli(cli, run("status"), env=env)
        assert pretty.stdout.count("\n") > 1, pretty.stdout
        assert json.loads(pretty.stdout)["loaded"] is False

        r = cli_json(cli, run("load-rom", rom), env=env)
        assert r["loaded"] is True and r["frames"] == 0, r
        r = cli_json(cli, run("run-frames", "2"), env=env)
        assert r["frames"] == 2, r
        r = cli_json(cli, run("set-input", "A,START"), env=env)
        assert r["frames"] == 2, r
        r = cli_json(cli, run("run-frames", "1"), env=env)
        assert r["frames"] == 3, r
        r = cli_json(cli, run("status"), env=env)
        assert r["loaded"] is True and r["frames"] == 3, r
        assert r["width"] == 256 and r["height"] == 384 and len(r["fb_hash"]) == 16, r

        r = cli_json(cli, run("memory-write", "0x02000400", "deadbeef"), env=env)
        assert r["len"] == 4 and r["hex"] == "deadbeef", r
        r = cli_json(cli, run("memory-read", "0x02000400", "4"), env=env)
        assert r["addr"] == 0x02000400 and r["hex"] == "deadbeef", r

        r = cli_json(cli, run("register-write", "arm9", "r5", "42"), env=env)
        assert r["cpu"] == "arm9" and r["name"] == "r5" and r["value"] == "0000002a", r
        r = cli_json(cli, run("register-read", "arm9", "r5"), env=env)
        assert r["value"] == "0000002a", r

        cli_json(cli, run("memory-write", "0x02000410", "1800a0e31eff2fe1"), env=env)
        r = cli_json(cli, run("disasm", "0x02000410", "2", "arm"), env=env)
        assert r["lines"] == [
            "0x02000410  e3a00018  mov r0, #0x18",
            "0x02000414  e12fff1e  bx lr",
        ], r

        r = cli_json(cli, run("fb-hash"), env=env)
        assert r["width"] == 256 and r["height"] == 384 and len(r["hash"]) == 16, r
        audio = cli_json(cli, run("audio-hash"), env=env)
        assert audio["samples"] > 0 and len(audio["hash"]) == 16, audio
        samples = cli_json(cli, run("audio-samples"), env=env)
        assert samples["count"] == audio["samples"], samples

        png_path = os.path.join(tmpdir, "uds_shot.png")
        r = cli_json(cli, run("screenshot", png_path, "--format", "png"), env=env)
        assert r["path"] == png_path and r["format"] == "png", r
        assert r["width"] == 256 and r["height"] == 384, r
        with open(png_path, "rb") as handle:
            png_bytes = handle.read()
        assert png_bytes[:8] == b"\x89PNG\r\n\x1a\n" and len(png_bytes) == r["bytes"], r

        state_path = os.path.join(tmpdir, "uds_state.bin")
        r = cli_json(cli, run("save-state", state_path), env=env)
        assert r["path"] == state_path and r["bytes"] == os.path.getsize(state_path), r
        cli_json(cli, run("run-frames", "2"), env=env)
        assert cli_json(cli, run("status"), env=env)["frames"] == 5
        r = cli_json(cli, run("load-state", state_path), env=env)
        assert r["frames"] == 3 and r["loaded"] is True, r
        r = cli_json(cli, run("reset"), env=env)
        assert r["frames"] == 0 and r["loaded"] is True, r

        err = cli_rpc_error(cli, run("memory-write", "0x08000000", "00"), env=env)
        assert err["code"] == -32000 and "read-only" in err["message"], err
        cli_usage_error(cli, run("screenshot", "x.png", "--format", "gif"), env=env, needle="invalid --format value")
        cli_usage_error(cli, run("disasm", "0x0", "2", "x86"), env=env, needle="invalid disasm mode")

        r = cli_json(cli, run("quit"), env=env)
        assert r["running"] is False, r
        assert daemon_proc.wait(timeout=10) == 0
        assert not os.path.exists(sock), "daemon socket was not removed"
    finally:
        if daemon_proc.poll() is None:
            daemon_proc.kill()
            daemon_proc.wait()
    print(f"socket smoke ok ({'env' if use_env else 'flag'})")


def smoke_http(cli, daemon, rom, tmpdir):
    port = free_port()
    daemon_proc = subprocess.Popen(
        [daemon, "--http", str(port)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    env = os.environ.copy()
    env.pop("DUST_CONTROL_SOCKET", None)
    try:
        wait_http(port, daemon_proc)
        prefix = ["--http", str(port)]

        def run(*args):
            return prefix + list(args)

        raw = run_cli(cli, run("--json", "status"), env=env)
        assert "\n" not in raw.stdout.strip(), raw.stdout
        r = json.loads(raw.stdout)
        assert r["loaded"] is False and r["running"] is True, r

        r = cli_json(cli, run("load-rom", rom), env=env)
        assert r["loaded"] is True, r
        r = cli_json(cli, run("run-frames", "2"), env=env)
        assert r["frames"] == 2, r

        r = cli_json(cli, run("memory-write", "0x02000400", "cafebabe"), env=env)
        assert r["hex"] == "cafebabe" and r["len"] == 4, r
        r = cli_json(cli, run("memory-read", "0x02000400", "4"), env=env)
        assert r["hex"] == "cafebabe", r
        r = cli_json(cli, run("register-write", "arm9", "r2", "0x1234"), env=env)
        assert r["value"] == "00001234", r
        r = cli_json(cli, run("register-read", "arm9", "r2"), env=env)
        assert r["value"] == "00001234", r

        cli_json(cli, run("memory-write", "0x02000410", "1800a0e31eff2fe1"), env=env)
        r = cli_json(cli, run("disasm", "0x02000410", "2", "arm"), env=env)
        assert r["lines"][0] == "0x02000410  e3a00018  mov r0, #0x18", r

        png_path = os.path.join(tmpdir, "http_shot.png")
        r = cli_json(cli, run("screenshot", png_path, "--format", "png"), env=env)
        assert r["format"] == "png" and r["width"] == 256, r
        with open(png_path, "rb") as handle:
            png_bytes = handle.read()
        assert png_bytes[:8] == b"\x89PNG\r\n\x1a\n" and len(png_bytes) == r["bytes"], r

        state_path = os.path.join(tmpdir, "http_state.bin")
        r = cli_json(cli, run("save-state", state_path), env=env)
        assert r["bytes"] == os.path.getsize(state_path), r
        cli_json(cli, run("run-frames", "1"), env=env)
        assert cli_json(cli, run("status"), env=env)["frames"] == 3
        r = cli_json(cli, run("load-state", state_path), env=env)
        assert r["frames"] == 2, r

        fb = cli_json(cli, run("fb-hash"), env=env)
        assert fb["width"] == 256 and fb["height"] == 384, fb
        audio = cli_json(cli, run("audio-hash"), env=env)
        assert audio["samples"] > 0 and len(audio["hash"]) == 16, audio
        samples = cli_json(cli, run("audio-samples"), env=env)
        assert samples["count"] == audio["samples"], samples

        err = cli_rpc_error(cli, run("memory-write", "0x08000000", "00"), env=env)
        assert err["code"] == -32000 and "read-only" in err["message"], err
        cli_usage_error(cli, run("bogus"), env=env, needle="unknown command")

        r = cli_json(cli, run("quit"), env=env)
        assert r["running"] is False, r
        assert daemon_proc.wait(timeout=10) == 0
    finally:
        if daemon_proc.poll() is None:
            daemon_proc.kill()
            daemon_proc.wait()
    print("http smoke ok")


def main():
    if len(sys.argv) != 4:
        print("usage: smoke.py <dust_desktop_control_cli> <dust_desktop_control> <rom.nds>", file=sys.stderr)
        return 2
    cli, daemon, rom = sys.argv[1], sys.argv[2], sys.argv[3]
    base_env = os.environ.copy()
    base_env.pop("DUST_CONTROL_SOCKET", None)
    with tempfile.TemporaryDirectory(prefix="dust_control_cli_smoke_") as tmpdir:
        check_global_cli(cli, base_env)
        smoke_socket(cli, daemon, rom, tmpdir, False)
        smoke_socket(cli, daemon, rom, tmpdir, True)
        smoke_http(cli, daemon, rom, tmpdir)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
