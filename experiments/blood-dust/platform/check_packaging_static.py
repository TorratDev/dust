#!/usr/bin/env python3
"""Offline static checks for Dust Blood UI packaging templates."""
from __future__ import annotations

import argparse
import configparser
import os
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

PLATFORM = Path(__file__).resolve().parent
TARGETS = ("linux", "macos", "windows")

REQUIRED_FILES = {
    "linux": [
        "dust-blood-ui.desktop",
        "dust-blood-ui.svg",
        "README.md",
        "THIRD-PARTY-NOTICES.md",
        "install.sh",
    ],
    "macos": [
        "Info.plist",
        "PACKAGE-README.md",
        "README.md",
        "THIRD-PARTY-NOTICES.md",
        "dust-blood-ui.svg",
        "package.sh",
    ],
    "windows": [
        "PACKAGE-README.md",
        "README.md",
        "THIRD-PARTY-NOTICES.md",
        "package.ps1",
        "installer.nsi",
    ],
}

EXPECTED_PLACEHOLDERS = {
    "linux/README.md": {"VERSION"},
    "macos/Info.plist": {"VERSION"},
    "macos/PACKAGE-README.md": {"VERSION", "ARCH"},
    "windows/PACKAGE-README.md": {"VERSION"},
}


def target_files() -> list[Path]:
    files: list[Path] = []
    for target in TARGETS:
        base = PLATFORM / target
        if base.is_dir():
            files.extend(p for p in sorted(base.rglob("*")) if p.is_file())
    return files


def check_required_files() -> tuple[list[str], str | None]:
    errors = []
    for target, names in REQUIRED_FILES.items():
        for name in names:
            path = PLATFORM / target / name
            if not path.is_file():
                errors.append(f"missing file: {target}/{name}")
            elif path.stat().st_size == 0:
                errors.append(f"empty file: {target}/{name}")
    return errors, None


def check_shell_syntax() -> tuple[list[str], str | None]:
    bash = shutil.which("bash")
    if bash is None:
        return [], "skipped: bash not found"
    scripts = sorted(PLATFORM.rglob("*.sh"))
    if not scripts:
        return ["no .sh scripts found under platform/"], None
    errors = []
    for script in scripts:
        proc = subprocess.run(
            [bash, "-n", str(script)], capture_output=True, text=True, check=False
        )
        if proc.returncode != 0:
            detail = proc.stderr.strip().splitlines()
            message = detail[0] if detail else f"exit {proc.returncode}"
            errors.append(f"bash -n failed for {script.relative_to(PLATFORM)}: {message}")
    return errors, None


def check_xml_files() -> tuple[list[str], str | None]:
    errors = []
    plists = sorted(PLATFORM.rglob("*.plist"))
    if not plists:
        errors.append("no .plist files found under platform/")
    for plist in plists:
        rel = plist.relative_to(PLATFORM)
        try:
            data = plistlib.loads(plist.read_bytes())
        except Exception as exc:  # noqa: BLE001 - report parse failure
            errors.append(f"invalid plist {rel}: {exc}")
            continue
        if plist.name != "Info.plist":
            continue
        required_keys = (
            "CFBundleDevelopmentRegion",
            "CFBundleDisplayName",
            "CFBundleExecutable",
            "CFBundleIdentifier",
            "CFBundleInfoDictionaryVersion",
            "CFBundleName",
            "CFBundlePackageType",
            "CFBundleShortVersionString",
            "CFBundleVersion",
            "LSMinimumSystemVersion",
            "NSHighResolutionCapable",
            "CFBundleDocumentTypes",
            "UTExportedTypeDeclarations",
        )
        for key in required_keys:
            if key not in data:
                errors.append(f"{rel}: missing plist key {key}")
        if data.get("CFBundleExecutable") != "dust-desktop-ui":
            errors.append(
                f"{rel}: CFBundleExecutable is {data.get('CFBundleExecutable')!r}, expected 'dust-desktop-ui'"
            )
        if data.get("CFBundlePackageType") != "APPL":
            errors.append(f"{rel}: CFBundlePackageType must be 'APPL'")
        if data.get("CFBundleShortVersionString") != "@@VERSION@@":
            errors.append(f"{rel}: CFBundleShortVersionString must use @@VERSION@@")
        if data.get("CFBundleVersion") != "@@VERSION@@":
            errors.append(f"{rel}: CFBundleVersion must use @@VERSION@@")
        if data.get("LSMinimumSystemVersion") != "15.0":
            errors.append(f"{rel}: LSMinimumSystemVersion must be '15.0'")
        if data.get("NSHighResolutionCapable") is not True:
            errors.append(f"{rel}: NSHighResolutionCapable must be true")

    svgs = sorted(PLATFORM.rglob("*.svg"))
    if not svgs:
        errors.append("no .svg files found under platform/")
    for svg in svgs:
        try:
            root = ET.fromstring(svg.read_bytes())
        except ET.ParseError as exc:
            errors.append(f"invalid SVG XML {svg.relative_to(PLATFORM)}: {exc}")
            continue
        tag = root.tag.rsplit("}", 1)[-1]
        if tag != "svg":
            errors.append(f"{svg.relative_to(PLATFORM)}: root element is <{tag}>, expected <svg>")
    return errors, None


def check_linux_desktop() -> tuple[list[str], str | None]:
    errors = []
    desktop = PLATFORM / "linux" / "dust-blood-ui.desktop"
    if not desktop.is_file():
        return ["missing file: linux/dust-blood-ui.desktop"], None
    parser = configparser.ConfigParser(interpolation=None)
    parser.optionxform = str
    try:
        parser.read_string(desktop.read_text(encoding="utf-8"), source=str(desktop))
    except configparser.Error as exc:
        return [f"cannot parse linux/dust-blood-ui.desktop: {exc}"], None
    if "Desktop Entry" not in parser:
        errors.append("linux/dust-blood-ui.desktop: missing [Desktop Entry] section")
        return errors, None
    entry = parser["Desktop Entry"]
    for key in (
        "Type",
        "Version",
        "Name",
        "Exec",
        "Icon",
        "Categories",
        "MimeType",
    ):
        if not entry.get(key, "").strip():
            errors.append(f"linux/dust-blood-ui.desktop: missing/empty key {key}")
    if entry.get("Type") != "Application":
        errors.append("linux/dust-blood-ui.desktop: Type must be Application")
    if entry.get("Version") != "1.0":
        errors.append("linux/dust-blood-ui.desktop: Version must be 1.0")
    try:
        exec_tokens = shlex.split(entry.get("Exec", ""))
    except ValueError as exc:
        errors.append(f"linux/dust-blood-ui.desktop: invalid Exec: {exc}")
        exec_tokens = []
    if not exec_tokens or exec_tokens[0] != "dust-desktop-ui":
        errors.append("linux/dust-blood-ui.desktop: Exec must start with dust-desktop-ui")
    if entry.get("Icon") != "dust-blood-ui":
        errors.append("linux/dust-blood-ui.desktop: Icon must be dust-blood-ui")
    if not entry.get("Icon", "").strip() or not (PLATFORM / "linux" / "dust-blood-ui.svg").is_file():
        errors.append("linux/dust-blood-ui.desktop: matching SVG icon missing")
    for key in ("Categories", "MimeType"):
        value = entry.get(key, "").strip()
        if value and not value.endswith(";"):
            errors.append(f"linux/dust-blood-ui.desktop: {key} must end with ';'")
    return errors, None


def check_windows_templates() -> tuple[list[str], str | None]:
    errors = []
    ps1 = PLATFORM / "windows" / "package.ps1"
    nsi = PLATFORM / "windows" / "installer.nsi"
    if not ps1.is_file():
        errors.append("missing file: windows/package.ps1")
    else:
        text = ps1.read_text(encoding="utf-8")
        for token in (
            "Set-StrictMode",
            "Win32NT",
            "dust_desktop_ui.main",
            "--release",
            "--opt 3",
            "--lto full",
            "dust-desktop-ui.exe",
            "dust-blood-ui-$Version-windows-x86_64",
            "LICENSE",
            "THIRD-PARTY-NOTICES.md",
            "PACKAGE-README.md",
            "@@VERSION@@",
            "Compress-Archive",
        ):
            if token not in text:
                errors.append(f"windows/package.ps1: missing required token {token!r}")
    if not nsi.is_file():
        errors.append("missing file: windows/installer.nsi")
    else:
        text = nsi.read_text(encoding="utf-8")
        for token in (
            "!ifndef VERSION",
            '!define APP_NAME "Dust Blood UI"',
            '!define APP_EXE "dust-desktop-ui.exe"',
            "dust-blood-ui-${VERSION}-windows-x86_64-setup.exe",
            r'File "${SOURCE_DIR}\${APP_EXE}"',
            r'File "${SOURCE_DIR}\README.md"',
            r'File "${SOURCE_DIR}\LICENSE"',
            r'File "${SOURCE_DIR}\THIRD-PARTY-NOTICES.md"',
            "WriteUninstaller",
            'Section "Uninstall"',
            'DeleteRegKey HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Dust Blood UI"',
            "RequestExecutionLevel admin",
            "Unicode True",
        ):
            if token not in text:
                errors.append(f"windows/installer.nsi: missing required token {token!r}")
    return errors, None


def check_placeholders() -> tuple[list[str], str | None]:
    errors = []
    allowed = {"VERSION", "ARCH"}
    for path in target_files():
        text = path.read_text(encoding="utf-8", errors="ignore")
        rel = path.relative_to(PLATFORM).as_posix()
        found = set(re.findall(r"@@([A-Za-z0-9_]+)@@", text))
        unexpected = sorted(found - allowed)
        if unexpected:
            errors.append(f"{rel}: unexpected placeholder(s): {', '.join(unexpected)}")
    for rel, expected in EXPECTED_PLACEHOLDERS.items():
        path = PLATFORM / rel
        if not path.is_file():
            errors.append(f"missing template for placeholder check: {rel}")
            continue
        text = path.read_text(encoding="utf-8")
        found = set(re.findall(r"@@([A-Za-z0-9_]+)@@", text))
        missing = sorted(expected - found)
        if missing:
            errors.append(f"{rel}: missing expected placeholder(s): {', '.join(missing)}")
    return errors, None


def check_hardcoded_paths() -> tuple[list[str], str | None]:
    errors = []
    forbidden = re.compile(r"/home/[A-Za-z0-9._-]+(?:/|\b)|/tmp/opencode(?:/|\b)")
    paths = []
    root_readme = PLATFORM / "README.md"
    if root_readme.is_file():
        paths.append(root_readme)
    paths.extend(target_files())
    for path in paths:
        text = path.read_text(encoding="utf-8", errors="ignore")
        rel = path.relative_to(PLATFORM).as_posix()
        for match in forbidden.finditer(text):
            errors.append(f"{rel}: contains hardcoded host path {match.group(0)!r}")
    return errors, None


def check_executable_bits() -> tuple[list[str], str | None]:
    errors = []
    scripts = sorted(PLATFORM.rglob("*.sh"))
    if not scripts:
        return ["no .sh scripts found under platform/"], None
    for script in scripts:
        rel = script.relative_to(PLATFORM).as_posix()
        if not (script.stat().st_mode & 0o111):
            errors.append(f"{rel}: not executable")
    install = PLATFORM / "linux" / "install.sh"
    if not install.is_file():
        errors.append("missing file: linux/install.sh")
    elif not os.access(install, os.X_OK):
        errors.append("linux/install.sh: not executable")
    return errors, None


def check_readme_limits() -> tuple[list[str], str | None]:
    errors = []
    readme = PLATFORM / "README.md"
    if not readme.is_file():
        errors.append("missing file: platform/README.md")
    else:
        text = " ".join(readme.read_text(encoding="utf-8").lower().split())
        for term in ("linux", "macos", "windows"):
            if term not in text:
                errors.append(f"platform/README.md: does not mention {term}")
        if not any(
            phrase in text
            for phrase in (
                "not built or tested",
                "only the linux packaging path is implemented",
                "not tested",
                "untested",
            )
        ):
            errors.append("platform/README.md: missing cross-platform limitation note")
    for target in ("macos", "windows"):
        path = PLATFORM / target / "README.md"
        if not path.is_file():
            errors.append(f"missing file: {target}/README.md")
            continue
        text = " ".join(path.read_text(encoding="utf-8").lower().split())
        if not any(
            phrase in text
            for phrase in ("not tested", "not built", "untested", "statically checked")
        ):
            errors.append(f"{target}/README.md: missing limitation note")
    return errors, None


CHECKS = (
    ("required-files", check_required_files),
    ("shell-syntax", check_shell_syntax),
    ("xml-plist", check_xml_files),
    ("linux-desktop", check_linux_desktop),
    ("windows-templates", check_windows_templates),
    ("placeholders", check_placeholders),
    ("hardcoded-paths", check_hardcoded_paths),
    ("executable-bits", check_executable_bits),
    ("readme-limits", check_readme_limits),
)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Run offline static checks on the Linux/macOS/Windows Dust Blood UI "
            "packaging templates. Exits nonzero on any failure."
        )
    )
    parser.parse_args(argv)

    failures = 0
    for name, func in CHECKS:
        errors, note = func()
        if errors:
            failures += 1
            print(f"FAIL {name}")
            for error in errors:
                print(f"  - {error}")
        else:
            suffix = f" ({note})" if note else ""
            print(f"PASS {name}{suffix}")
    if failures:
        print(f"RESULT: FAIL ({failures} of {len(CHECKS)} check groups failed)")
        return 1
    print(f"RESULT: PASS ({len(CHECKS)} check groups)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
