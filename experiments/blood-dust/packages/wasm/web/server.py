#!/usr/bin/env python3
"""Static dev server for the Dust Blood WASM web shell (stdlib only).

Serves the web shell with correct WASM/PWA MIME types and no-store caching so
edits are picked up on reload. No COOP/COEP headers are required.
"""

from __future__ import annotations

import argparse
import functools
import sys
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

WEB_DIR = Path(__file__).resolve().parent

MIME_TYPES = {
    ".wasm": "application/wasm",
    ".webmanifest": "application/manifest+json",
    ".js": "text/javascript",
    ".mjs": "text/javascript",
    ".svg": "image/svg+xml",
    ".json": "application/json",
    ".dstate": "application/octet-stream",
    ".sav": "application/octet-stream",
}


class DevHandler(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, **MIME_TYPES}

    def end_headers(self) -> None:
        # Dev server: never cache the shell or WASM so reloads see changes.
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()

    def log_message(self, format: str, *args: object) -> None:
        super().log_message(format, *args)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Static development server for the Dust Blood WASM web shell. "
            "Serves index.html and dust_blood.wasm with application/wasm and "
            "no-store caching. No COOP/COEP headers are needed."
        )
    )
    parser.add_argument(
        "--host",
        default="127.0.0.1",
        help="bind address (default: 127.0.0.1; use 0.0.0.0 to expose on LAN)",
    )
    parser.add_argument(
        "--port",
        type=int,
        default=8080,
        help="port to listen on (default: 8080)",
    )
    parser.add_argument(
        "--directory",
        default=str(WEB_DIR),
        help="directory to serve (default: the directory containing server.py)",
    )
    args = parser.parse_args(argv)

    directory = Path(args.directory).resolve()
    if not directory.is_dir():
        parser.error(f"directory does not exist: {directory}")

    handler = functools.partial(DevHandler, directory=str(directory))
    try:
        server = ThreadingHTTPServer((args.host, args.port), handler)
    except OSError as exc:
        print(f"error: cannot bind {args.host}:{args.port}: {exc}", file=sys.stderr)
        return 1

    display_host = "localhost" if args.host in ("0.0.0.0", "::") else args.host
    url = f"http://{display_host}:{server.server_port}/"
    print(f"Serving {directory}")
    print(f"Open {url} in a browser (Ctrl+C to stop).")
    print("Service workers/PWA install work on localhost; production requires HTTPS.")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nStopping server.")
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
