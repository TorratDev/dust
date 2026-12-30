#!/usr/bin/env python3
"""Runtime QA test for the Dust Blood web shell dev server (stdlib only).

Starts server.py as a subprocess on an ephemeral port, checks HTTP status,
MIME types, no-store/nosniff headers, HEAD, traversal rejection, unknown-path
404, and clean SIGINT shutdown. Exits non-zero with clear output on failure.
"""

from __future__ import annotations

import http.client
import os
import re
import select
import signal
import subprocess
import sys
import time
from pathlib import Path

WEB_DIR = Path(__file__).resolve().parent.parent
SERVER = WEB_DIR / "server.py"

# path -> (expected content-type prefix, optional)
GET_CHECKS = {
    "/": ("text/html", False),
    "/index.html": ("text/html", False),
    "/app.js": ("text/javascript", False),
    "/manifest.webmanifest": ("application/manifest+json", False),
    "/sw.js": ("text/javascript", False),
    "/server.py": ("text/x-python", False),
    "/icons/icon.svg": ("image/svg+xml", False),
    "/dust_blood.wasm": ("application/wasm", True),
}

FAILURES: list[str] = []
PASSES: list[str] = []


def check(cond: bool, label: str) -> None:
    if cond:
        PASSES.append(label)
    else:
        FAILURES.append(label)


def read_port(proc: subprocess.Popen[bytes], timeout: float = 10.0) -> int:
    deadline = time.monotonic() + timeout
    found = b""
    fd = proc.stdout.fileno()
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(
                f"server exited early rc={proc.returncode}: {found.decode(errors='replace').strip()}"
            )
        rlist, _, _ = select.select([fd], [], [], 0.2)
        if rlist:
            chunk = os.read(fd, 4096)
            if not chunk:
                continue
            found += chunk
            match = re.search(rb"Open http://[^:]+:(\d+)/", found)
            if match:
                return int(match.group(1))
    raise RuntimeError(
        f"timed out waiting for server port; output: {found.decode(errors='replace').strip()}"
    )


def request(port: int, method: str, path: str) -> tuple[int, dict[str, str], bytes]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        conn.putrequest(method, path)
        conn.endheaders()
        resp = conn.getresponse()
        body = resp.read()
        headers = {k.lower(): v for k, v in resp.getheaders()}
        return resp.status, headers, body
    finally:
        conn.close()


def main() -> int:
    if not SERVER.is_file():
        print(f"FAIL: missing server.py at {SERVER}")
        return 1

    proc = subprocess.Popen(
        [sys.executable, "-u", str(SERVER), "--host", "127.0.0.1", "--port", "0"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    try:
        try:
            port = read_port(proc)
        except Exception as exc:  # noqa: BLE001
            print(f"FAIL: could not start server: {exc}")
            return 1
        PASSES.append(f"server bound ephemeral port {port}")

        for path, (expected_ct, optional) in GET_CHECKS.items():
            if optional and not (WEB_DIR / path.lstrip("/")).is_file():
                PASSES.append(f"GET {path}: skipped (optional file absent)")
                continue
            status, headers, body = request(port, "GET", path)
            check(status == 200, f"GET {path} status 200 (got {status})")
            ct = headers.get("content-type", "")
            check(ct.startswith(expected_ct), f"GET {path} Content-Type starts {expected_ct!r} (got {ct!r})")
            check(
                headers.get("cache-control") == "no-store",
                f"GET {path} Cache-Control: no-store (got {headers.get('cache-control')!r})",
            )
            check(
                headers.get("x-content-type-options") == "nosniff",
                f"GET {path} X-Content-Type-Options: nosniff (got {headers.get('x-content-type-options')!r})",
            )
            check(len(body) > 0, f"GET {path} body non-empty")

        status, headers, body = request(port, "HEAD", "/index.html")
        check(status == 200, f"HEAD /index.html status 200 (got {status})")
        check(
            headers.get("cache-control") == "no-store",
            f"HEAD /index.html Cache-Control: no-store (got {headers.get('cache-control')!r})",
        )
        check(
            headers.get("x-content-type-options") == "nosniff",
            f"HEAD /index.html X-Content-Type-Options: nosniff (got {headers.get('x-content-type-options')!r})",
        )

        for bad in ("/../etc/passwd", "/%2e%2e/%2e%2e/etc/passwd", "/no-such-path-xyz"):
            status, _, body = request(port, "GET", bad)
            check(status in (403, 404), f"GET {bad} rejected with 403/404 (got {status})")
            check(b"root:" not in body, f"GET {bad} does not leak /etc/passwd")
    finally:
        if proc.poll() is None:
            proc.send_signal(signal.SIGINT)
            try:
                out, _ = proc.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                out, _ = proc.communicate()
                FAILURES.append("server did not exit within 5s after SIGINT")
        else:
            out = proc.stdout.read() if proc.stdout else b""

    check(proc.returncode == 0, f"server exited cleanly rc=0 after SIGINT (got {proc.returncode})")

    for msg in FAILURES:
        print(f"FAIL: {msg}")
    for msg in PASSES:
        print(f"PASS: {msg}")
    if FAILURES:
        print(f"\nFAILED: {len(FAILURES)} runtime check(s) failed")
        return 1
    print(f"\nPASS: all {len(PASSES)} runtime checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
