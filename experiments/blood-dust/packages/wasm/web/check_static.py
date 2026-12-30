#!/usr/bin/env python3
"""Offline static checks for the Dust Blood WASM web shell/PWA (F4).

Validates the browserless shell only (no browser, server, or WASM build needed):
required files, manifest/icon integrity, index.html references and app.js IDs,
control/button wiring, service worker cache/precache/lifecycle, README sync,
forbidden remote URLs/shell eval, and JS syntax via `node --check` when Node is
available. Exits 0 with PASS lines, non-zero with FAIL details.
"""

from __future__ import annotations

import argparse
import ast
import json
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlsplit

WEB_DIR = Path(__file__).resolve().parent
INDEX = WEB_DIR / "index.html"
APP = WEB_DIR / "app.js"
SW = WEB_DIR / "sw.js"
MANIFEST = WEB_DIR / "manifest.webmanifest"
AUDIO_WORKLET = WEB_DIR / "audio-worklet.js"
ICON = WEB_DIR / "icons" / "icon.svg"
README = WEB_DIR / "README.md"
WASM = WEB_DIR / "dust_blood.wasm"
SERVER = WEB_DIR / "server.py"

EXPECTED_SERVER_MIME = {
    ".wasm": "application/wasm",
    ".webmanifest": "application/manifest+json",
    ".js": "text/javascript",
    ".svg": "image/svg+xml",
    ".json": "application/json",
    ".dstate": "application/octet-stream",
    ".sav": "application/octet-stream",
}

REQUIRED_FILES = [
    INDEX,
    APP,
    SW,
    MANIFEST,
    AUDIO_WORKLET,
    ICON,
    README,
    SERVER,
]

REQUIRED_PRECACHE = {
    "./",
    "./index.html",
    "./app.js",
    "./audio-worklet.js",
    "./manifest.webmanifest",
    "./icons/icon.svg",
    "./dust_blood.wasm",
}

EXPECTED_TOUCH_BITS = {"0", "1", "2", "3", "4", "5", "8", "9", "10", "11", "12", "13"}

EXPECTED_CONTROL_TAGS = {
    "consoleSelect": "select",
    "romInput": "input",
    "pauseBtn": "button",
    "resetBtn": "button",
    "saveStateBtn": "button",
    "loadStateBtn": "button",
    "exportStateBtn": "button",
    "importStateBtn": "button",
    "clearStateBtn": "button",
    "importStateInput": "input",
    "backupSelect": "select",
    "importBatteryBtn": "button",
    "downloadBatteryBtn": "button",
    "clearBatteryBtn": "button",
    "importBatteryInput": "input",
    "screenshotBtn": "button",
    "smokeBtn": "button",
    "installBtn": "button",
    "updateBtn": "button",
    "screen": "canvas",
    "status": "div",
    "touchControls": "div",
    "dropOverlay": "div",
}

FORBIDDEN_JS_PATTERNS = [
    (r"\beval\s*\(", "eval("),
    (r"\bnew\s+Function\s*\(", "new Function("),
    (r"\bdocument\.write(?:ln)?\s*\(", "document.write("),
    (r"\.innerHTML\s*=", ".innerHTML ="),
    (r"\binsertAdjacentHTML\s*\(", "insertAdjacentHTML("),
]

PASSES: list[str] = []
FAILURES: list[str] = []
SKIPS: list[str] = []


def ok(label: str) -> None:
    PASSES.append(label)


def fail(group: str, message: str) -> None:
    FAILURES.append(f"{group}: {message}")


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def parse_attrs(tag_text: str) -> dict[str, str]:
    attrs: dict[str, str] = {}
    for name, value in re.findall(
        r'([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*["\']([^"\']*)["\']', tag_text
    ):
        attrs[name.lower()] = value
    return attrs


def start_tags(html: str) -> list[tuple[str, dict[str, str]]]:
    tags: list[tuple[str, dict[str, str]]] = []
    for match in re.finditer(r"<([a-zA-Z][\w-]*)\b([^>]*)>", html):
        tags.append((match.group(1).lower(), parse_attrs(match.group(2))))
    return tags


def is_relative_local(value: str) -> bool:
    parsed = urlsplit(value)
    return bool(value) and not parsed.scheme and not parsed.netloc and not value.startswith("//")


def is_within_web(path: Path) -> bool:
    try:
        path.resolve().relative_to(WEB_DIR.resolve())
        return True
    except ValueError:
        return False


def check_server_validation() -> None:
    if not SERVER.is_file() or SERVER.stat().st_size == 0:
        return
    text = read(SERVER)
    try:
        tree = ast.parse(text, filename=str(SERVER))
    except SyntaxError as exc:
        fail("files", f"server.py Python syntax error: {exc}")
        return

    mime: object = None
    for node in ast.walk(tree):
        if isinstance(node, ast.Assign) and any(
            isinstance(target, ast.Name) and target.id == "MIME_TYPES" for target in node.targets
        ):
            try:
                mime = ast.literal_eval(node.value)
            except Exception:  # noqa: BLE001 - report below if not a literal dict
                mime = None
    if not isinstance(mime, dict):
        fail("files", "server.py missing literal MIME_TYPES dict")
    else:
        for ext, expected in EXPECTED_SERVER_MIME.items():
            if mime.get(ext) != expected:
                fail(
                    "files",
                    f"server.py MIME_TYPES[{ext!r}] should be {expected!r}, got {mime.get(ext)!r}",
                )

    server_patterns = [
        (r"extensions_map\s*=\s*\{[^}]*\*\*MIME_TYPES", "DevHandler extensions_map must merge MIME_TYPES"),
        (
            r'send_header\(\s*["\']Cache-Control["\']\s*,\s*["\']no-store["\']',
            'server.py must send Cache-Control: no-store',
        ),
        (
            r'send_header\(\s*["\']X-Content-Type-Options["\']\s*,\s*["\']nosniff["\']',
            "server.py must send X-Content-Type-Options: nosniff",
        ),
        (r"\bThreadingHTTPServer\s*\(", "server.py must use ThreadingHTTPServer"),
        (r'["\']--directory["\']', "server.py must accept --directory"),
        (r"functools\.partial\(\s*DevHandler\s*,\s*directory\s*=", "server.py must pass --directory to DevHandler"),
    ]
    for pattern, message in server_patterns:
        if not re.search(pattern, text):
            fail("files", message)


def check_required_files() -> None:
    before = len(FAILURES)
    for path in REQUIRED_FILES:
        if not path.is_file():
            fail("files", f"missing required file: {path.relative_to(WEB_DIR)}")
        elif path.stat().st_size == 0:
            fail("files", f"required file is empty: {path.relative_to(WEB_DIR)}")

    if WASM.is_file():
        data = WASM.read_bytes()
        if len(data) < 8 or data[:4] != b"\x00asm":
            fail("files", "dust_blood.wasm is present but has no valid wasm header")
        else:
            ok(f"files: optional dust_blood.wasm present with valid wasm header ({len(data)} bytes)")
    else:
        SKIPS.append(
            "files: optional dust_blood.wasm is absent (allowed before copying a build; offline WASM unavailable)"
        )

    check_server_validation()

    if len(FAILURES) == before:
        ok("files: required shell/PWA files exist, are non-empty, and server.py static checks pass")


def check_manifest(index_theme_color: str | None) -> None:
    if not MANIFEST.is_file():
        fail("manifest", "missing manifest.webmanifest")
        return
    try:
        manifest = json.loads(read(MANIFEST))
    except Exception as exc:  # noqa: BLE001 - report invalid JSON clearly
        fail("manifest", f"invalid JSON: {exc}")
        return
    if not isinstance(manifest, dict):
        fail("manifest", "top-level JSON value is not an object")
        return

    before = len(FAILURES)
    name = manifest.get("name")
    if not isinstance(name, str) or not name.strip():
        fail("manifest", "missing/non-string name")

    start_url = manifest.get("start_url")
    if not isinstance(start_url, str) or not is_relative_local(start_url):
        fail("manifest", f"start_url must be a relative local URL, got {start_url!r}")
    elif start_url != "./":
        fail("manifest", f"start_url should match documented './' start URL, got {start_url!r}")

    scope = manifest.get("scope")
    if scope is not None and (not isinstance(scope, str) or not is_relative_local(scope)):
        fail("manifest", f"scope must be a relative local URL, got {scope!r}")
    elif scope != "./":
        fail("manifest", f"scope should match documented './', got {scope!r}")

    if manifest.get("display") != "standalone":
        fail("manifest", f"display should be 'standalone', got {manifest.get('display')!r}")

    theme = manifest.get("theme_color")
    background = manifest.get("background_color")
    for key, value in (("theme_color", theme), ("background_color", background)):
        if not isinstance(value, str) or not re.fullmatch(r"#[0-9a-fA-F]{6}", value):
            fail("manifest", f"{key} is not a #rrggbb color: {value!r}")
    if isinstance(theme, str) and index_theme_color is not None and theme.lower() != index_theme_color.lower():
        fail(
            "manifest",
            f"theme_color {theme} does not match index.html meta theme-color {index_theme_color}",
        )
    readme = read(README) if README.is_file() else ""
    for key, value in (("theme_color", theme), ("background_color", background)):
        if isinstance(value, str) and value.lower() not in readme.lower():
            fail("README", f"does not document manifest {key} {value}")

    icons = manifest.get("icons")
    if not isinstance(icons, list) or not icons:
        fail("manifest", "icons must be a non-empty list")
    else:
        for pos, icon in enumerate(icons):
            if not isinstance(icon, dict):
                fail("manifest", f"icons[{pos}] is not an object")
                continue
            src = icon.get("src")
            if not isinstance(src, str) or not is_relative_local(src) or src.startswith("/"):
                fail("manifest", f"icons[{pos}].src is not a relative local path: {src!r}")
                continue
            icon_path = (WEB_DIR / src).resolve()
            if not is_within_web(icon_path) or not icon_path.is_file():
                fail("manifest", f"icon file missing or outside web dir: {src}")
                continue
            size = icon_path.stat().st_size
            if size == 0:
                fail("manifest", f"icon file is empty: {src}")
            if not isinstance(icon.get("sizes"), str) or not icon["sizes"].strip():
                fail("manifest", f"icons[{pos}] missing sizes")
            icon_type = icon.get("type")
            if not isinstance(icon_type, str) or not icon_type.strip():
                fail("manifest", f"icons[{pos}] missing type")
            elif icon_path.suffix.lower() == ".svg" and icon_type.lower() != "image/svg+xml":
                fail("manifest", f"icons[{pos}].type does not match SVG icon: {icon_type!r}")
            purpose = icon.get("purpose")
            if purpose is not None and not any(
                token in ("any", "maskable") for token in str(purpose).lower().split()
            ):
                fail("manifest", f"icons[{pos}].purpose should include any/maskable, got {purpose!r}")
            if icon_path.suffix.lower() == ".svg":
                try:
                    root = ET.fromstring(icon_path.read_text(encoding="utf-8"))
                except Exception as exc:  # noqa: BLE001
                    fail("manifest", f"icon SVG is not valid XML: {exc}")
                    continue
                tag = root.tag.rsplit("}", 1)[-1].lower()
                if tag != "svg":
                    fail("manifest", f"icon XML root is not <svg>: {root.tag}")
                viewbox = root.attrib.get("viewBox")
                dims: tuple[float, float] | None = None
                if viewbox:
                    parts = viewbox.replace(",", " ").split()
                    if len(parts) == 4:
                        try:
                            w, h = float(parts[2]), float(parts[3])
                            dims = (w, h)
                        except ValueError:
                            pass
                elif root.attrib.get("width") and root.attrib.get("height"):
                    try:
                        dims = (
                            float(re.sub(r"[a-z%]+$", "", root.attrib["width"])),
                            float(re.sub(r"[a-z%]+$", "", root.attrib["height"])),
                        )
                    except ValueError:
                        pass
                if dims is None or dims[0] < 48 or dims[1] < 48:
                    fail(
                        "manifest",
                        f"icon SVG needs a positive viewBox/width/height of at least 48: {icon_path.name}",
                    )

    if len(FAILURES) == before:
        ok("manifest: JSON fields, colors, relative start/scope, and icons are valid")


def check_index() -> None:
    if not INDEX.is_file():
        fail("index", "missing index.html")
        return
    index = read(INDEX)
    before = len(FAILURES)

    links = [parse_attrs(tag) for tag in re.findall(r"<link\b[^>]*>", index, re.IGNORECASE)]
    manifest_links = [
        link for link in links if "manifest" in link.get("rel", "").lower().split()
    ]
    if not manifest_links:
        fail("index", "missing <link rel=manifest>")
    for link in manifest_links:
        href = link.get("href", "")
        if not is_relative_local(href) or href.startswith("/"):
            fail("index", f"manifest link href is not relative/local: {href!r}")
        elif (WEB_DIR / href).resolve() != MANIFEST.resolve():
            fail("index", f"manifest link does not point to manifest.webmanifest: {href!r}")

    icon_links = [
        link
        for link in links
        if any("icon" in token for token in link.get("rel", "").lower().split())
    ]
    if not any("icon" == token.lower() for link in icon_links for token in link.get("rel", "").split()):
        fail("index", "missing <link rel=icon>")
    for link in icon_links:
        href = link.get("href", "")
        if not is_relative_local(href) or href.startswith("/"):
            fail("index", f"icon link href is not relative/local: {href!r}")
            continue
        target = (WEB_DIR / href).resolve()
        if not is_within_web(target) or not target.is_file() or target.stat().st_size == 0:
            fail("index", f"icon link target missing or empty: {href!r}")

    scripts = re.findall(r"<script\b([^>]*)>(.*?)</script>", index, re.IGNORECASE | re.DOTALL)
    app_script_found = False
    for attrs_text, body in scripts:
        attrs = parse_attrs(attrs_text)
        src = attrs.get("src")
        if not src:
            if body.strip():
                fail("index", "inline <script> content is forbidden")
            else:
                fail("index", "script tag without src")
            continue
        if not is_relative_local(src) or src.startswith("/"):
            fail("index", f"script src is not relative/local: {src!r}")
            continue
        target = (WEB_DIR / src).resolve()
        if not is_within_web(target) or not target.is_file():
            fail("index", f"script src missing: {src!r}")
            continue
        if target == APP.resolve():
            app_script_found = True
            if attrs.get("type", "").lower() != "module":
                fail("index", "app.js script tag should use type=\"module\"")
    if not app_script_found:
        fail("index", "missing <script type=\"module\" src=\"./app.js\">")

    theme_meta = None
    for meta in re.findall(r"<meta\b[^>]*>", index, re.IGNORECASE):
        attrs = parse_attrs(meta)
        if attrs.get("name", "").lower() == "theme-color":
            theme_meta = attrs.get("content")
    if not theme_meta:
        fail("index", "missing <meta name=theme-color>")

    if re.search(r"<[^>]+\son[a-z]+\s*=", index, re.IGNORECASE):
        fail("index", "inline event handler attribute (on*=) is forbidden")
    if "javascript:" in index.lower():
        fail("index", "javascript: URL is forbidden")

    if len(FAILURES) == before:
        ok("index: manifest/icon/script references and theme-color meta are valid")


def check_index_controls_and_ids() -> None:
    if not INDEX.is_file() or not APP.is_file():
        fail("controls", "missing index.html or app.js")
        return
    index = read(INDEX)
    app = read(APP)
    before = len(FAILURES)

    id_values = re.findall(r"\bid\s*=\s*[\"']([^\"']+)[\"']", index)
    ids: dict[str, str] = {}
    tag_by_id: dict[str, str] = {}
    for tag, attrs in start_tags(index):
        tag_id = attrs.get("id")
        if tag_id is not None:
            if tag_id in ids:
                fail("controls", f"duplicate id in index.html: {tag_id}")
            ids[tag_id] = tag_id
            tag_by_id[tag_id] = tag
    referenced: set[str] = set(
        re.findall(r'getElementById\(\s*["\']([^"\']+)["\']', app)
    )
    for selector in re.findall(r'querySelector(?:All)?\(\s*["\']([^"\']+)["\']', app):
        for match in re.finditer(r"#([A-Za-z_][\w-]*)", selector):
            referenced.add(match.group(1))
    if not referenced:
        fail("controls", "no getElementById/querySelector IDs found in app.js")
    missing = sorted(referenced - set(ids))
    if missing:
        fail("controls", f"app.js references IDs missing from index.html: {', '.join(missing)}")

    for element_id, expected_tag in EXPECTED_CONTROL_TAGS.items():
        if element_id not in ids:
            fail("controls", f"missing control element id: {element_id}")
        elif tag_by_id.get(element_id) != expected_tag:
            fail(
                "controls",
                f"#{element_id} should be <{expected_tag}>, got <{tag_by_id.get(element_id)}>",
            )

    bit_buttons = re.findall(r"<button\b[^>]*\bdata-bit\b[^>]*>", index, re.IGNORECASE)
    bit_values: list[str] = []
    labels: set[str] = set()
    for button in bit_buttons:
        attrs = parse_attrs(button)
        bit = attrs.get("data-bit")
        if bit is None:
            continue
        bit_values.append(bit)
        label = attrs.get("aria-label")
        if not label:
            fail("controls", f"on-screen button data-bit={bit} missing aria-label")
        else:
            labels.add(label)
    if len(bit_values) != len(EXPECTED_TOUCH_BITS) or set(bit_values) != EXPECTED_TOUCH_BITS:
        fail(
            "controls",
            f"on-screen touch button data-bit set mismatch: got {sorted(bit_values)}",
        )
    if len(bit_values) != len(set(bit_values)):
        fail("controls", "duplicate on-screen touch data-bit values")
    required_labels = {"A", "B", "X", "Y", "L", "R", "Start", "Select", "Up", "Down", "Left", "Right"}
    if not required_labels.issubset(labels):
        fail("controls", f"missing on-screen button labels: {sorted(required_labels - labels)}")

    touch_start = index.find('id="touchControls"')
    status_start = index.find('<div id="status"')
    if touch_start < 0:
        fail("controls", "missing #touchControls container")
    else:
        for match in re.finditer(r"<button\b[^>]*\bdata-bit\b[^>]*>", index, re.IGNORECASE):
            if not (touch_start < match.start() < (status_start if status_start > 0 else len(index))):
                fail("controls", "on-screen touch button is outside the #touchControls block before #status")
                break
    if "data-bit" not in app:
        fail("controls", "app.js does not read data-bit touch controls")
    if not re.search(
        r"\.touch-controls\s*\{[^}]*display\s*:\s*none", index, re.DOTALL
    ) or not re.search(
        r"@media[^{]*(?:pointer\s*:\s*coarse|hover\s*:\s*none)[^{]*\{[^}]*\.touch-controls\s*\{[^}]*display\s*:\s*flex",
        index,
        re.DOTALL,
    ):
        fail("controls", "on-screen .touch-controls responsive show/hide CSS missing")
    if not re.search(r"\bcanvas\s*\{[^}]*touch-action\s*:\s*none", index, re.DOTALL):
        fail("controls", "canvas touch-action: none CSS missing")

    if len(FAILURES) == before:
        ok(
            f"controls: {len(referenced)} app.js IDs and {len(bit_values)} on-screen buttons match index.html"
        )


def resolve_cache_name(sw_text: str, readme_text: str) -> None:
    prefix_match = re.search(r'const\s+CACHE_PREFIX\s*=\s*["\']([^"\']+)["\']', sw_text)
    name_match = re.search(r"const\s+CACHE_NAME\s*=\s*([^;\n]+)", sw_text)
    before = len(FAILURES)
    if not prefix_match:
        fail("sw", "missing CACHE_PREFIX string constant")
        prefix = None
    else:
        prefix = prefix_match.group(1)
    if not name_match:
        fail("sw", "missing CACHE_NAME constant")
        return
    expr = name_match.group(1).strip()
    cache_name = None
    literal = re.fullmatch(r"[\"']([^\"']+)[\"']", expr)
    template = re.fullmatch(r"`\$\{CACHE_PREFIX\}([^`]*)`", expr)
    if literal:
        cache_name = literal.group(1)
    elif template and prefix is not None:
        cache_name = prefix + template.group(1)
    else:
        fail("sw", f"unsupported CACHE_NAME expression: {expr!r}")
    if cache_name is None or prefix is None:
        return
    if not prefix.startswith("dust-blood-"):
        fail("sw", f"CACHE_PREFIX should start with 'dust-blood-', got {prefix!r}")
    if not cache_name.startswith(prefix):
        fail("sw", f"CACHE_NAME {cache_name!r} does not start with CACHE_PREFIX {prefix!r}")
    version = cache_name[len(prefix):]
    if not re.fullmatch(r"v\d+", version):
        fail("sw", f"CACHE_NAME version suffix should be vN, got {version!r}")

    readme_versions = set(re.findall(r"\bdust-blood-v\d+\b", readme_text))
    if cache_name not in readme_versions:
        fail("README", f"does not document current sw.js cache version {cache_name!r}")
    stale = sorted(readme_versions - {cache_name})
    if stale:
        fail("README", f"documents stale cache version(s) {stale}; sw.js is {cache_name!r}")
    if len(FAILURES) == before:
        ok(f"sw: cache version {cache_name} matches README")


def check_sw() -> None:
    if not SW.is_file():
        fail("sw", "missing sw.js")
        return
    sw = read(SW)
    readme = read(README) if README.is_file() else ""
    before = len(FAILURES)

    resolve_cache_name(sw, readme)

    assets_match = re.search(r"const\s+SHELL_ASSETS\s*=\s*\[(.*?)\]\s*;", sw, re.DOTALL)
    if not assets_match:
        fail("sw", "missing SHELL_ASSETS array")
        entries: list[str] = []
    else:
        entries = re.findall(r"[\"']([^\"']+)[\"']", assets_match.group(1))
    if not entries:
        fail("sw", "SHELL_ASSETS is empty")
    if len(entries) != len(set(entries)):
        fail("sw", "SHELL_ASSETS contains duplicate entries")
    missing_required = sorted(REQUIRED_PRECACHE - set(entries))
    if missing_required:
        fail("sw", f"SHELL_ASSETS missing required shell assets: {missing_required}")
    for asset in entries:
        if not is_relative_local(asset) or not asset.startswith("./"):
            fail("sw", f"precache entry is not a ./-relative local path: {asset!r}")
            continue
        if ".." in Path(asset).parts:
            fail("sw", f"precache entry escapes web dir: {asset!r}")
            continue
        if asset == "./":
            target = INDEX
        else:
            target = WEB_DIR / asset[2:]
        if not is_within_web(target):
            fail("sw", f"precache entry escapes web dir: {asset!r}")
            continue
        if asset == "./dust_blood.wasm" and not target.is_file():
            SKIPS.append("sw: precache includes optional dust_blood.wasm (file not present; cached when built)")
            continue
        if not target.is_file() or target.stat().st_size == 0:
            fail("sw", f"precache asset missing or empty: {asset}")

    required_lifecycle = [
        (r'addEventListener\s*\(\s*["\']install["\']', "install event listener"),
        (r"caches\.open\s*\(\s*CACHE_NAME\s*\)", "install caches.open(CACHE_NAME)"),
        (r"cache\.add\s*\(", "install cache.add(...)"),
        (r"Promise\.allSettled\s*\(", "install tolerates missing optional assets (Promise.allSettled)"),
        (r'addEventListener\s*\(\s*["\']activate["\']', "activate event listener"),
        (r"caches\.keys\s*\(", "activate caches.keys() cleanup"),
        (r"startsWith\s*\(\s*CACHE_PREFIX\s*\)", "activate prefix filter startsWith(CACHE_PREFIX)"),
        (r"!==\s*CACHE_NAME", "activate keeps current CACHE_NAME"),
        (r"caches\.delete\s*\(", "activate caches.delete(...) old cache cleanup"),
        (r"clients\.claim\s*\(", "activate clients.claim()"),
        (r'addEventListener\s*\(\s*["\']message["\']', "message event listener"),
        (r"SKIP_WAITING", "SKIP_WAITING message handling"),
        (r"skipWaiting\s*\(", "self.skipWaiting() call"),
        (r'addEventListener\s*\(\s*["\']fetch["\']', "fetch event listener"),
        (r'method\s*!==\s*["\']GET["\']', "fetch GET-only guard"),
        (r"url\.origin\s*!==\s*self\.location\.origin", "fetch same-origin guard"),
        (r"cache\.match\s*\(", "cache-first cache.match"),
        (r"fetch\s*\(\s*request\s*\)", "network fetch fallback"),
        (r"request\.mode\s*===\s*[\"\']navigate[\"\']", "navigate fallback logic"),
        (r'cache\.match\s*\(\s*["\']\.\/index\.html["\']\s*\)', "offline cached index.html fallback"),
        (r"status\s*:\s*503", "offline 503 response"),
    ]
    for pattern, label in required_lifecycle:
        if not re.search(pattern, sw):
            fail("sw", f"missing {label}")
    if re.search(r"\b(?:eval|Function)\s*\(", sw):
        fail("sw", "forbidden dynamic code eval/Function in service worker")

    if len(FAILURES) == before:
        ok(
            f"sw: cache {len(entries)} precache assets and install/activate/message/fetch lifecycle are valid"
        )


def check_app_integration() -> None:
    if not APP.is_file():
        fail("app", "missing app.js")
        return
    app = read(APP)
    before = len(FAILURES)
    checks = [
        (
            r'serviceWorker\s*\.\s*register\s*\(\s*["\']\.\/sw\.js["\']\s*\)',
            "registers ./sw.js via navigator.serviceWorker",
        ),
        (r"location\.protocol\.startsWith\s*\(\s*[\"\']http[\"\']\s*\)", "http(s) protocol guard for SW registration"),
        (r"SKIP_WAITING", "posts SKIP_WAITING to waiting service worker"),
        (r"beforeinstallprompt", "handles beforeinstallprompt"),
        (r"appinstalled", "handles appinstalled"),
        (r"updatefound", "handles service worker updatefound"),
        (r"controllerchange", "handles service worker controllerchange"),
        (r"function\s+setupInstallPrompt\s*\(", "defines setupInstallPrompt helper"),
        (r"function\s+setupSwUpdate\s*\(", "defines setupSwUpdate helper"),
        (r'addModule\s*\(\s*["\']\.\/audio-worklet\.js["\']\s*\)', "loads ./audio-worklet.js"),
        (r'fetch\s*\(\s*["\']\.\/dust_blood\.wasm["\']\s*\)', "fetches ./dust_blood.wasm"),
    ]
    for pattern, label in checks:
        if not re.search(pattern, app):
            fail("app", f"missing {label}")
    if len(FAILURES) == before:
        ok("app: PWA registration, SW update message, audio worklet and wasm paths are wired")


def check_forbidden_code() -> None:
    before = len(FAILURES)
    targets = [INDEX, APP, SW, AUDIO_WORKLET]
    for path in targets:
        if not path.is_file():
            continue
        text = read(path)
        for match in re.finditer(r"(?i)\b(?:https?|wss?)://[^\s\"'<>)]+", text):
            fail("forbidden", f"{path.name}: absolute URL not allowed: {match.group(0)}")
        if path in (APP, SW, AUDIO_WORKLET):
            for pattern, label in FORBIDDEN_JS_PATTERNS:
                if re.search(pattern, text):
                    fail("forbidden", f"{path.name}: forbidden {label}")
        if "javascript:" in text.lower():
            fail("forbidden", f"{path.name}: javascript: URL not allowed")
    if len(FAILURES) == before:
        ok("forbidden: no absolute remote URLs, inline handlers, or shell eval/document.write patterns")


def check_readme() -> None:
    if not README.is_file():
        fail("README", "missing README.md")
        return
    readme = read(README)
    before = len(FAILURES)
    required_terms = [
        "manifest.webmanifest",
        "sw.js",
        "icons/icon.svg",
        "audio-worklet.js",
        "dust_blood.wasm",
        "CACHE_NAME",
        "SKIP_WAITING",
        "clients.claim()",
        "On-Screen Touch Controls",
        "Keyboard Controls",
        "Pause/Resume",
        "Reset",
        "Save State",
        "Load State",
        "Export State",
        "Import State",
        "Clear Saved State",
        "Import Battery",
        "Download Battery",
        "Clear Battery",
        "Screenshot",
        "Open ROM",
        "Install App",
        "Update & Reload",
        "check_static.py",
    ]
    for term in required_terms:
        if term not in readme:
            fail("README", f"missing documentation term: {term!r}")
    if len(FAILURES) == before:
        ok("README: documents cache version, precache assets, controls, and check_static.py")


def check_js_syntax() -> None:
    node = shutil.which("node")
    if not node:
        SKIPS.append("node: Node.js not available on PATH; skipped JS syntax checks")
        return
    before = len(FAILURES)
    for path in (APP, SW, AUDIO_WORKLET):
        if not path.is_file():
            continue
        try:
            proc = subprocess.run(
                [node, "--check", str(path)],
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
        except Exception as exc:  # noqa: BLE001
            fail("node", f"{path.name}: could not run node --check: {exc}")
            continue
        if proc.returncode != 0:
            detail = (proc.stderr or proc.stdout).strip().replace("\n", " | ")
            fail("node", f"{path.name}: node --check failed: {detail}")
    if len(FAILURES) == before:
        ok("node: node --check passed for app.js, sw.js, audio-worklet.js")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Offline static integrity checks for the Dust Blood WASM web shell/PWA. "
            "Checks required files, manifest/icons, index.html references and app.js IDs/controls, "
            "service worker cache version/precache/lifecycle, README consistency, forbidden remote "
            "URLs/eval, and JS syntax via node --check if Node is installed."
        )
    )
    parser.add_argument(
        "--version",
        action="version",
        version="Dust Blood web check_static.py",
    )
    parser.parse_args(argv)

    check_required_files()
    index_text = read(INDEX) if INDEX.is_file() else ""
    index_theme = None
    for meta in re.findall(r"<meta\b[^>]*>", index_text, re.IGNORECASE):
        attrs = parse_attrs(meta)
        if attrs.get("name", "").lower() == "theme-color":
            index_theme = attrs.get("content")
            break
    check_manifest(index_theme)
    check_index()
    check_index_controls_and_ids()
    check_sw()
    check_app_integration()
    check_forbidden_code()
    check_readme()
    check_js_syntax()

    for msg in FAILURES:
        print(f"FAIL: {msg}")
    for msg in PASSES:
        print(f"PASS: {msg}")
    for msg in SKIPS:
        print(f"SKIP: {msg}")

    if FAILURES:
        print(f"\nFAILED: {len(FAILURES)} check(s) failed")
        return 1
    print(f"\nPASS: all {len(PASSES)} static check groups passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
