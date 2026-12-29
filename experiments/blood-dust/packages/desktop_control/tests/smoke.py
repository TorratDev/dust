#!/usr/bin/env python3
"""Self-contained stdio + AF_UNIX + HTTP + MCP smoke test for dust_desktop_control."""

import base64
import http.client
import json
import os
import queue
import socket
import subprocess
import sys
import tempfile
import threading
import time


class Pipe:
    """Subprocess stdin/stdout wrapper that bounds every write and readline."""

    _EOF = object()

    def __init__(self, reader, writer, timeout=10.0):
        self._reader = reader
        self._writer = writer
        self._timeout = timeout
        self._lines = queue.Queue()
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self):
        try:
            while True:
                line = self._reader.readline()
                if not line:
                    break
                self._lines.put(line)
            self._lines.put(self._EOF)
        except BaseException as exc:
            self._lines.put(exc)

    def write(self, data):
        errors = []

        def push():
            try:
                self._writer.write(data)
                self._writer.flush()
            except BaseException as exc:
                errors.append(exc)

        thread = threading.Thread(target=push, daemon=True)
        thread.start()
        thread.join(self._timeout)
        if thread.is_alive():
            raise AssertionError(
                f"timed out writing to subprocess stdin after {self._timeout}s"
            )
        if errors:
            raise errors[0]

    def flush(self):
        pass

    def readline(self):
        try:
            item = self._lines.get(timeout=self._timeout)
        except queue.Empty:
            raise AssertionError(
                f"timed out reading from subprocess stdout after {self._timeout}s"
            ) from None
        if item is self._EOF:
            return b""
        if isinstance(item, BaseException):
            raise item
        return item

    def close(self):
        self._writer.close()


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
        pipe = Pipe(proc.stdout, proc.stdin)
        writer = reader = pipe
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
        png_path = os.path.join(tmpdir, "stdio_shot.png")
        png = send(writer, 13, "screenshot", {"path": png_path, "format": "png"}, reader=reader)["result"]
        assert png["format"] == "png" and png["width"] == 256 and png["height"] == 384, png
        with open(png_path, "rb") as handle:
            png_bytes = handle.read()
        assert png_bytes[:8] == b"\x89PNG\r\n\x1a\n" and len(png_bytes) == png["bytes"], png
        inline_png = send(writer, 14, "screenshot", {"format": "png"}, reader=reader)["result"]
        assert inline_png["format"] == "png" and inline_png["width"] == 256, inline_png
        decoded_png = base64.b64decode(inline_png["base64"])
        assert decoded_png[:8] == b"\x89PNG\r\n\x1a\n" and len(decoded_png) == inline_png["bytes"], inline_png
        bad_format = send(writer, 15, "screenshot", {"format": "gif"}, reader=reader)
        assert bad_format["error"]["code"] == -32602, bad_format
        r = send(writer, 17, "memory_write", {"addr": 0x02000400, "hex": "deadbeef"}, reader=reader)
        assert r["result"]["len"] == 4 and r["result"]["hex"] == "deadbeef", r
        r = send(writer, 18, "memory_read", {"addr": 0x02000400, "len": 4}, reader=reader)
        assert r["result"]["hex"] == "deadbeef", r
        r = send(writer, 19, "memory_write", {"addr": 0x02000404, "value": 0x12345678, "width": 4}, reader=reader)
        assert r["result"]["hex"] == "78563412", r
        r = send(writer, 20, "memory_read", {"addr": 0x02000404, "len": 4}, reader=reader)
        assert r["result"]["hex"] == "78563412", r
        r = send(writer, 21, "register_write", {"name": "r5", "value": 42}, reader=reader)
        assert r["result"]["name"] == "r5" and r["result"]["value"] == "0000002a", r
        r = send(writer, 22, "register_read", {"name": "r5"}, reader=reader)
        assert r["result"]["value"] == "0000002a", r
        r = send(writer, 23, "cpu_state", {"cpu": "arm9"}, reader=reader)
        assert r["result"]["registers"]["r5"] == "0000002a" and "cpsr" in r["result"], r
        send(writer, 24, "memory_write", {"addr": 0x02000410, "hex": "1800a0e31eff2fe1"}, reader=reader)
        r = send(writer, 25, "disasm", {"addr": 0x02000410, "count": 2, "mode": "arm"}, reader=reader)
        assert r["result"]["lines"] == [
            "0x02000410  e3a00018  mov r0, #0x18",
            "0x02000414  e12fff1e  bx lr",
        ], r
        send(writer, 26, "memory_write", {"addr": 0x02000420, "hex": "18207047"}, reader=reader)
        r = send(writer, 27, "disasm", {"addr": 0x02000420, "count": 2, "mode": "thumb"}, reader=reader)
        assert r["result"]["lines"] == [
            "0x02000420  2018  mov r0, #0x18",
            "0x02000422  4770  bx lr",
        ], r
        r = send(writer, 28, "memory_write", {"addr": 0x08000000, "hex": "00"}, reader=reader)
        assert r["error"]["code"] == -32000 and "read-only" in r["error"]["message"], r
        r = send(writer, 29, "quit", reader=reader)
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
        s.settimeout(10.0)
        # Buffered: inline save_state payloads are multi-MB, and an unbuffered
        # byte stream reads them one byte per syscall.
        f = s.makefile("rwb")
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
        assert saved["bytes"] > 0 and len(base64.b64decode(saved["base64"])) == saved["bytes"], saved["bytes"]
        r = send(f, 6, "load_state", {"base64": saved["base64"]})
        assert r["result"]["frames"] == 2, r
        r = send(f, 50, "memory_write", {"addr": 0x02000400, "hex": "cafebabe"})
        assert r["result"]["hex"] == "cafebabe", r
        r = send(f, 51, "memory_read", {"addr": 0x02000400, "len": 4})
        assert r["result"]["hex"] == "cafebabe", r
        r = send(f, 52, "register_write", {"name": "r0", "value": 7})
        assert r["result"]["value"] == "00000007", r
        r = send(f, 53, "register_read", {"name": "r0"})
        assert r["result"]["value"] == "00000007", r
        f.close()
        s.close()

        s2 = wait_connect(sock_path, proc)
        s2.settimeout(10.0)
        f2 = s2.makefile("rwb")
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


def oversized_line():
    return b"a" * (16 * 1024 * 1024 + 1024) + b"\n"


def assert_line_too_large(payload, label):
    lines = payload.splitlines()
    assert len(lines) == 1, (label, payload[:200])
    reply = json.loads(lines[0])
    assert reply["jsonrpc"] == "2.0" and reply["id"] is None, reply
    err = reply["error"]
    assert err["code"] == -32700 and "line exceeds" in err["message"], reply


def smoke_stdio_overflow(binary):
    proc = subprocess.Popen(
        [binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        try:
            out, err = proc.communicate(oversized_line(), timeout=30)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, err = proc.communicate()
            raise AssertionError(f"stdio overflow did not exit: {out[:200]!r} {err[:200]!r}")
        assert proc.returncode == 0, (proc.returncode, out[:200], err[:200])
        assert_line_too_large(out, "stdio")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def smoke_socket_overflow(binary, rom, tmpdir):
    sock_path = os.path.join(tmpdir, "overflow.sock")
    proc = subprocess.Popen(
        [binary, "--socket", sock_path], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    try:
        payload = oversized_line()
        for i in range(20):
            s = wait_connect(sock_path, proc)
            try:
                s.settimeout(15.0)
                try:
                    s.sendall(payload)
                except ConnectionResetError as exc:
                    raise AssertionError(f"uds overflow #{i} reset during send") from exc
                chunks = []
                while True:
                    try:
                        chunk = s.recv(4096)
                    except ConnectionResetError as exc:
                        raise AssertionError(
                            f"uds overflow #{i} reset before clean EOF"
                        ) from exc
                    except socket.timeout:
                        raise AssertionError(
                            f"uds overflow #{i} did not close connection within 15s"
                        ) from None
                    if not chunk:
                        break
                    chunks.append(chunk)
            finally:
                s.close()
            assert_line_too_large(b"".join(chunks), f"uds #{i}")

        stalled = wait_connect(sock_path, proc)
        try:
            stalled.settimeout(15.0)
            stalled.sendall(b"a" * (16 * 1024 * 1024 + 1024))
            chunks = []
            while True:
                chunk = stalled.recv(4096)
                if not chunk:
                    break
                chunks.append(chunk)
            assert_line_too_large(b"".join(chunks), "uds no-newline")
            s2 = wait_connect(sock_path, proc)
            try:
                s2.settimeout(5.0)
                f2 = s2.makefile("rwb")
                try:
                    r = send(f2, 1, "load_rom", {"path": rom})
                    assert r["result"]["loaded"] is True, r
                    r = send(f2, 2, "quit")
                    assert r["result"]["running"] is False, r
                finally:
                    f2.close()
            finally:
                s2.close()
        finally:
            stalled.close()
        assert proc.wait(timeout=10) == 0
        assert not os.path.exists(sock_path), "socket file was not removed"
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def mcp_send(writer, message, reader):
    writer.write((json.dumps(message) + "\n").encode())
    writer.flush()
    line = reader.readline()
    if not line:
        raise AssertionError(f"no response for {message.get('method')}")
    return json.loads(line)


def mcp_call(writer, reader, i, name, arguments=None):
    params = {"name": name}
    if arguments is not None:
        params["arguments"] = arguments
    reply = mcp_send(writer, {
        "jsonrpc": "2.0", "id": i, "method": "tools/call", "params": params,
    }, reader)
    assert reply["jsonrpc"] == "2.0" and reply["id"] == i, reply
    result = reply["result"]
    assert not result.get("isError"), reply
    content = result["content"]
    assert len(content) == 1 and content[0]["type"] == "text", result
    return json.loads(content[0]["text"])


def smoke_mcp(binary, rom):
    proc = subprocess.Popen(
        [binary, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        pipe = Pipe(proc.stdout, proc.stdin)
        writer = reader = pipe
        init = mcp_send(writer, {
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "smoke", "version": "1"},
            },
        }, reader)
        assert init["jsonrpc"] == "2.0" and init["id"] == 1, init
        res = init["result"]
        assert res["protocolVersion"] and isinstance(res["capabilities"]["tools"], dict), res
        assert res["serverInfo"]["name"] == "dust_desktop_control", res

        writer.write((json.dumps({
            "jsonrpc": "2.0", "method": "notifications/initialized",
        }) + "\n").encode())
        writer.flush()

        listed = mcp_send(writer, {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}, reader)
        assert listed["jsonrpc"] == "2.0" and listed["id"] == 2, listed
        tools = listed["result"]["tools"]
        names = {tool["name"] for tool in tools}
        expected = {
            "status", "load_rom", "run_frames", "screenshot", "memory_read",
            "memory_write", "register_read", "register_write", "cpu_state", "disasm",
            "reset", "set_input", "save_state", "load_state", "audio_hash",
            "audio_samples", "fb_hash",
        }
        assert names == expected, names
        for tool in tools:
            assert tool["description"], tool
            assert isinstance(tool["inputSchema"], dict), tool
            assert tool["inputSchema"]["type"] == "object", tool
        shot_tool = next(tool for tool in tools if tool["name"] == "screenshot")
        assert shot_tool["inputSchema"]["properties"]["format"]["enum"] == ["ppm", "png"], shot_tool
        assert "required" not in shot_tool["inputSchema"], shot_tool
        mw_tool = next(tool for tool in tools if tool["name"] == "memory_write")
        assert mw_tool["inputSchema"]["required"] == ["addr"], mw_tool
        assert mw_tool["inputSchema"]["properties"]["width"]["enum"] == [1, 2, 4], mw_tool
        dis_tool = next(tool for tool in tools if tool["name"] == "disasm")
        assert dis_tool["inputSchema"]["properties"]["mode"]["enum"] == ["auto", "arm", "thumb"], dis_tool
        assert dis_tool["inputSchema"]["required"] == ["addr"], dis_tool

        loaded = mcp_call(writer, reader, 3, "load_rom", {"path": rom})
        assert loaded["loaded"] is True, loaded
        ran = mcp_call(writer, reader, 4, "run_frames", {"frames": 2})
        assert ran["frames"] == 2, ran
        status = mcp_call(writer, reader, 5, "status")
        assert status["loaded"] is True and status["frames"] == 2, status
        assert status["width"] == 256 and status["height"] == 384, status
        assert len(status["fb_hash"]) == 16, status
        mem = mcp_call(writer, reader, 6, "memory_read", {"addr": 0x02000000, "len": 4})
        assert mem["len"] == 4 and len(mem["hex"]) == 8, mem
        png = mcp_call(writer, reader, 9, "screenshot", {"format": "png"})
        assert png["format"] == "png" and png["width"] == 256 and png["height"] == 384, png
        png_bytes = base64.b64decode(png["base64"])
        assert png_bytes[:8] == b"\x89PNG\r\n\x1a\n" and len(png_bytes) == png["bytes"], png

        mw = mcp_call(writer, reader, 10, "memory_write", {"addr": 0x02000400, "hex": "deadbeef"})
        assert mw["hex"] == "deadbeef" and mw["len"] == 4, mw
        mr = mcp_call(writer, reader, 11, "memory_read", {"addr": 0x02000400, "len": 4})
        assert mr["hex"] == "deadbeef", mr
        rw = mcp_call(writer, reader, 12, "register_write", {"name": "r4", "value": 99})
        assert rw["name"] == "r4" and rw["value"] == "00000063", rw
        rr = mcp_call(writer, reader, 13, "register_read", {"name": "r4"})
        assert rr["value"] == "00000063", rr
        cs = mcp_call(writer, reader, 14, "cpu_state")
        assert cs["cpu"] == "arm9" and cs["registers"]["r4"] == "00000063", cs
        mcp_call(writer, reader, 15, "memory_write", {"addr": 0x02000410, "hex": "1800a0e31eff2fe1"})
        dis = mcp_call(writer, reader, 16, "disasm", {"addr": 0x02000410, "count": 2, "mode": "arm"})
        assert dis["lines"] == [
            "0x02000410  e3a00018  mov r0, #0x18",
            "0x02000414  e12fff1e  bx lr",
        ], dis
        dis_err = mcp_send(writer, {
            "jsonrpc": "2.0", "id": 17, "method": "tools/call",
            "params": {"name": "memory_write", "arguments": {"addr": 0x08000000, "hex": "00"}},
        }, reader)
        assert dis_err["result"]["isError"] is True, dis_err
        payload = json.loads(dis_err["result"]["content"][0]["text"])
        assert "read-only" in payload["error"]["message"], payload

        bad = mcp_send(writer, {"jsonrpc": "2.0", "id": 7, "method": "bogus"}, reader)
        assert bad["error"]["code"] == -32601, bad
        bad_tool = mcp_send(writer, {
            "jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "nope"},
        }, reader)
        assert bad_tool["error"]["code"] == -32602, bad_tool

        writer.close()
        assert proc.wait(timeout=10) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def http_request(port, method, path, body=None, headers=None, timeout=30):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        hdrs = dict(headers or {})
        if body is not None and "Content-Type" not in hdrs:
            hdrs["Content-Type"] = "application/json"
        conn.request(method, path, body=body, headers=hdrs)
        resp = conn.getresponse()
        data = resp.read()
        resp_headers = {k.lower(): v for k, v in resp.getheaders()}
        return resp.status, resp_headers, data
    finally:
        conn.close()


def http_rpc(port, i, method, params=None):
    req = {"jsonrpc": "2.0", "id": i, "method": method}
    if params is not None:
        req["params"] = params
    status, headers, body = http_request(port, "POST", "/rpc", json.dumps(req).encode())
    assert status == 200, (status, body)
    assert headers.get("content-type", "").startswith("application/json"), headers
    reply = json.loads(body)
    assert reply["jsonrpc"] == "2.0" and reply["id"] == i, reply
    return reply


def raw_http(port, payload, allow_send_error=False, timeout=5.0):
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    try:
        try:
            s.sendall(payload)
        except (BrokenPipeError, ConnectionResetError):
            if not allow_send_error:
                raise
        chunks = []
        while True:
            chunk = s.recv(4096)
            if not chunk:
                break
            chunks.append(chunk)
        data = b"".join(chunks)
    finally:
        s.close()
    head, _, body = data.partition(b"\r\n\r\n")
    lines = head.decode().split("\r\n")
    status = int(lines[0].split(" ")[1])
    return status, lines[0], body


def exact_header_payload(total_bytes, path="/health"):
    prefix = f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Fill: ".encode()
    suffix = b"\r\n\r\n"
    return prefix + b"a" * (total_bytes - len(prefix) - len(suffix)) + suffix


def wait_http(port, proc, timeout=5.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if proc.poll() is not None:
            raise AssertionError(f"http daemon exited early: {proc.returncode} {proc.stderr.read()}")
        try:
            remaining = max(0.05, min(1.0, end - time.monotonic()))
            status, _, _ = http_request(port, "GET", "/health", timeout=remaining)
            if status == 200:
                return
        except (OSError, http.client.HTTPException):
            pass
        time.sleep(0.02)
    raise AssertionError("http server did not become ready")


def smoke_http(binary, rom, tmpdir):
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    proc = subprocess.Popen(
        [binary, "--http", str(port)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        wait_http(port, proc)

        status, headers, body = http_request(port, "GET", "/health")
        assert status == 200, status
        assert headers.get("content-type", "").startswith("application/json"), headers
        health = json.loads(body)
        assert health["ok"] is True and len(health["version"]) > 0, health

        r = http_rpc(port, 1, "status")
        assert r["result"]["loaded"] is False, r
        r = http_rpc(port, 2, "load_rom", {"path": rom})
        assert r["result"]["loaded"] is True, r
        r = http_rpc(port, 3, "run_frames", {"frames": 2})
        assert r["result"]["frames"] == 2, r
        state_path = os.path.join(tmpdir, "http_state.bin")
        r = http_rpc(port, 4, "save_state", {"path": state_path})
        assert r["result"]["bytes"] == os.path.getsize(state_path), r
        inline = http_rpc(port, 30, "save_state")["result"]
        assert len(inline["base64"]) > 8 * 1024 * 1024, len(inline["base64"])
        assert len(base64.b64decode(inline["base64"])) == inline["bytes"], inline["bytes"]
        r = http_rpc(port, 31, "run_frames", {"frames": 2})
        assert r["result"]["frames"] == 4, r
        r = http_rpc(port, 32, "load_state", {"base64": inline["base64"]})
        assert r["result"]["loaded"] is True and r["result"]["frames"] == 2, r
        r = http_rpc(port, 5, "memory_read", {"addr": 0x02000000, "len": 4})
        assert r["result"]["len"] == 4 and len(r["result"]["hex"]) == 8, r
        r = http_rpc(port, 6, "fb_hash")
        assert r["result"]["width"] == 256 and r["result"]["height"] == 384, r
        png_path = os.path.join(tmpdir, "http_shot.png")
        r = http_rpc(port, 7, "screenshot", {"path": png_path, "format": "png"})
        assert r["result"]["format"] == "png" and r["result"]["width"] == 256, r
        with open(png_path, "rb") as handle:
            png_bytes = handle.read()
        assert png_bytes[:8] == b"\x89PNG\r\n\x1a\n" and len(png_bytes) == r["result"]["bytes"], r

        r = http_rpc(port, 20, "memory_write", {"addr": 0x02000400, "hex": "deadbeef"})
        assert r["result"]["hex"] == "deadbeef", r
        r = http_rpc(port, 21, "memory_read", {"addr": 0x02000400, "len": 4})
        assert r["result"]["hex"] == "deadbeef", r
        r = http_rpc(port, 22, "register_write", {"name": "r2", "value": 0x1234})
        assert r["result"]["value"] == "00001234", r
        r = http_rpc(port, 23, "register_read", {"name": "r2"})
        assert r["result"]["value"] == "00001234", r
        http_rpc(port, 24, "memory_write", {"addr": 0x02000410, "hex": "1800a0e31eff2fe1"})
        r = http_rpc(port, 25, "disasm", {"addr": 0x02000410, "count": 2, "mode": "arm"})
        assert r["result"]["lines"][0] == "0x02000410  e3a00018  mov r0, #0x18", r
        r = http_rpc(port, 26, "memory_write", {"addr": 0x08000000, "hex": "00"})
        assert r["error"]["code"] == -32000 and "read-only" in r["error"]["message"], r

        status, headers, body = http_request(port, "GET", "/events")
        assert status == 200, status
        assert headers.get("content-type", "").startswith("text/event-stream"), headers
        text = body.decode()
        assert text.startswith("data: ") and text.endswith("\n\n"), text
        event = json.loads(text[len("data: "):-2])
        assert event["loaded"] is True and event["frames"] == 2, event

        status, headers, body = http_request(port, "POST", "/rpc", b"{not json")
        assert status == 400, status
        assert headers.get("content-type", "").startswith("application/json"), headers
        assert json.loads(body)["error"]["code"] == -32700, body

        status, headers, body = http_request(port, "POST", "/rpc", json.dumps({
            "jsonrpc": "2.0", "id": 9, "method": "bogus",
        }).encode())
        assert status == 200, status
        assert json.loads(body)["error"]["code"] == -32601, body

        status, headers, body = http_request(port, "POST", "/rpc", json.dumps({
            "jsonrpc": "2.0", "method": "status",
        }).encode())
        assert status == 204 and body == b"", (status, body)

        status, headers, body = http_request(port, "GET", "/nope")
        assert status == 404, status
        assert json.loads(body)["error"], body

        status, headers, body = http_request(port, "GET", "/rpc")
        assert status == 405 and headers.get("allow") == "POST", (status, headers)
        status, headers, body = http_request(port, "POST", "/health", b"")
        assert status == 405 and headers.get("allow") == "GET", (status, headers)

        status, line, body = raw_http(
            port, b"POST /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        assert status == 411, (line, body)
        status, line, body = raw_http(
            port,
            b"POST /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 16777217\r\n\r\n")
        assert status == 413, (line, body)

        status, line, body = raw_http(port, exact_header_payload(65536))
        assert status == 200, (line, body)
        status, line, body = raw_http(port, exact_header_payload(65537))
        assert status == 431, (line, body)

        early_body = b"x" * (256 * 1024)
        status, line, body = raw_http(
            port,
            b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: "
            + str(len(early_body)).encode() + b"\r\n\r\n" + early_body,
        )
        assert status == 200, (line, body)
        status, line, body = raw_http(
            port,
            b"POST /nope HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: "
            + str(len(early_body)).encode() + b"\r\n\r\n" + early_body,
        )
        assert status == 404, (line, body)
        status, line, body = raw_http(
            port,
            b"GET /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: "
            + str(len(early_body)).encode() + b"\r\n\r\n" + early_body,
        )
        assert status == 405, (line, body)
        status, line, body = raw_http(
            port,
            b"POST /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 16777217\r\n\r\n"
            + early_body,
            allow_send_error=True,
        )
        assert status == 413 and b"payload too large" in body, (line, body)

        full_body = b"x" * (16 * 1024 * 1024 + 1)
        prefix = (
            b"POST /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\n"
            b"Content-Length: 16777217\r\nX-Fill: "
        )
        suffix = b"\r\n\r\n"
        header = prefix + b"a" * (4096 - len(prefix) - len(suffix)) + suffix
        assert len(header) == 4096
        status, line, body = raw_http(
            port,
            header + full_body,
            allow_send_error=True,
            timeout=15.0,
        )
        assert status == 413 and b"payload too large" in body, (line, body)
        status, headers, body = http_request(port, "GET", "/health")
        assert status == 200 and json.loads(body)["ok"] is True, (status, body)

        r = http_rpc(port, 10, "quit")
        assert r["result"]["running"] is False, r
        assert proc.wait(timeout=10) == 0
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
        smoke_stdio_overflow(binary)
        print("stdio overflow smoke ok")
        smoke_socket_overflow(binary, rom, tmpdir)
        print("socket overflow smoke ok")
        smoke_mcp(binary, rom)
        print("mcp smoke ok")
        smoke_http(binary, rom, tmpdir)
        print("http smoke ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
