#!/usr/bin/env python3
"""Offline static checks for the Dust Blood Android host skeleton (F4).

Runs with python3 only; no Android SDK, NDK, Gradle, or Kotlin compiler needed.
Exits 0 when every check passes, non-zero with clear failures otherwise.
"""

from __future__ import annotations

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ANDROID_DIR = Path(__file__).resolve().parent
APP_DIR = ANDROID_DIR / "app"
BLOOD_DIR = ANDROID_DIR.parents[1]
JNI_DIR = BLOOD_DIR / "packages" / "android_jni"
COMMON_API = BLOOD_DIR / "packages" / "common" / "src" / "console_api.blood"
CABI_LIB = BLOOD_DIR / "packages" / "cabi" / "src" / "lib.blood"
CABI_PACKAGE = BLOOD_DIR / "packages" / "cabi" / "package.blood"
CORE_HEADER = BLOOD_DIR / "target" / "dust_core.h"

MAIN_ACTIVITY = APP_DIR / "src" / "main" / "java" / "com" / "torratdev" / "dust" / "MainActivity.kt"
EMULATOR_HOST = APP_DIR / "src" / "main" / "java" / "com" / "torratdev" / "dust" / "EmulatorHost.kt"
MANIFEST = APP_DIR / "src" / "main" / "AndroidManifest.xml"
RES_DIR = APP_DIR / "src" / "main" / "res"
APP_GRADLE = APP_DIR / "build.gradle.kts"
NATIVE_CORE_KT = JNI_DIR / "kotlin" / "NativeCore.kt"
DUST_JNI_C = JNI_DIR / "c" / "dust_jni.c"
DUST_JNI_H = JNI_DIR / "c" / "dust_jni.h"
README = ANDROID_DIR / "README.md"

ANDROID_NS = "{http://schemas.android.com/apk/res/android}"

PASSES: list[str] = []
FAILURES: list[str] = []


def ok(label: str) -> None:
    PASSES.append(label)


def fail(group: str, message: str) -> None:
    FAILURES.append(f"{group}: {message}")


def line_of(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


def find_matching(text: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    for i in range(open_idx, len(text)):
        if text[i] == open_ch:
            depth += 1
        elif text[i] == close_ch:
            depth -= 1
            if depth == 0:
                return i
    return -1


def split_top_level(s: str) -> list[str]:
    parts: list[str] = []
    start = 0
    depth = 0
    for i, ch in enumerate(s):
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append(s[start:i])
            start = i + 1
    tail = s[start:]
    if parts or tail.strip():
        parts.append(tail)
    return [p.strip() for p in parts if p.strip()]


def split_top_level_char(s: str, sep: str) -> tuple[str, str] | None:
    depth = 0
    for i, ch in enumerate(s):
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == sep and depth == 0:
            return s[:i], s[i + 1 :]
    return None


def mask_kotlin(text: str) -> tuple[str, list[tuple[int, str]]]:
    """Blank comments/strings/chars while preserving offsets and newlines."""
    out = list(text)
    errors: list[tuple[int, str]] = []
    n = len(text)

    def blank(start: int, end: int) -> None:
        for k in range(start, end):
            if out[k] != "\n":
                out[k] = " "

    i = 0
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            if j == -1:
                j = n
            blank(i, j)
            i = j
        elif c == "/" and i + 1 < n and text[i + 1] == "*":
            start = i
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text.startswith("/*", i):
                    depth += 1
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            if depth > 0:
                errors.append((line_of(text, start), "unterminated block comment"))
            blank(start, i)
        elif text.startswith('"""', i):
            start = i
            i += 3
            closed = False
            while i < n:
                if text.startswith('"""', i):
                    i += 3
                    closed = True
                    break
                i += 1
            if not closed:
                errors.append((line_of(text, start), "unterminated raw string literal"))
            blank(start, i)
        elif c == '"':
            start = i
            i += 1
            closed = False
            while i < n:
                ch = text[i]
                if ch == "\\":
                    i += 2
                    continue
                if ch == '"':
                    i += 1
                    closed = True
                    break
                if ch == "\n":
                    break
                i += 1
            if not closed:
                errors.append((line_of(text, start), "unterminated string literal"))
            blank(start, i)
        elif c == "'":
            start = i
            i += 1
            closed = False
            while i < n:
                ch = text[i]
                if ch == "\\":
                    i += 2
                    continue
                if ch == "'":
                    i += 1
                    closed = True
                    break
                if ch == "\n":
                    break
                i += 1
            if not closed:
                errors.append((line_of(text, start), "unterminated char literal"))
            blank(start, i)
        else:
            i += 1
    return "".join(out), errors


def mask_c(text: str) -> tuple[str, list[tuple[int, str]]]:
    out = list(text)
    errors: list[tuple[int, str]] = []
    n = len(text)

    def blank(start: int, end: int) -> None:
        for k in range(start, end):
            if out[k] != "\n":
                out[k] = " "

    i = 0
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            if j == -1:
                j = n
            blank(i, j)
            i = j
        elif c == "/" and i + 1 < n and text[i + 1] == "*":
            start = i
            end = text.find("*/", i + 2)
            if end == -1:
                errors.append((line_of(text, start), "unterminated block comment"))
                end = n
            else:
                end += 2
            blank(i, end)
            i = end
        elif c in ('"', "'"):
            quote = c
            start = i
            i += 1
            closed = False
            while i < n:
                ch = text[i]
                if ch == "\\":
                    i += 2
                    continue
                if ch == quote:
                    i += 1
                    closed = True
                    break
                if ch == "\n":
                    break
                i += 1
            if not closed:
                errors.append((line_of(text, start), "unterminated literal"))
            blank(start, i)
        else:
            i += 1
    return "".join(out), errors


def check_balance(masked: str, original: str) -> list[str]:
    pairs = {")": "(", "]": "[", "}": "{"}
    stack: list[tuple[str, int]] = []
    errs: list[str] = []
    for idx, ch in enumerate(masked):
        if ch in "([{":
            stack.append((ch, line_of(original, idx)))
        elif ch in ")]}":
            if not stack or stack[-1][0] != pairs[ch]:
                errs.append(f"unexpected '{ch}' at line {line_of(original, idx)}")
            else:
                stack.pop()
    for ch, line in stack:
        errs.append(f"unclosed '{ch}' from line {line}")
    return errs


def parse_kotlin_params(params_str: str) -> tuple[list[tuple[str, str]], int, int]:
    params: list[tuple[str, str]] = []
    min_args = 0
    for raw in split_top_level(params_str):
        eq = split_top_level_char(raw, "=")
        decl = raw if eq is None else eq[0]
        if eq is None:
            min_args += 1
        if ":" not in decl:
            raise ValueError(f"cannot parse Kotlin parameter: {raw!r}")
        name, typ = decl.split(":", 1)
        typ = typ.strip()
        typ = re.sub(r"\s+", " ", typ)
        params.append((name.strip(), typ))
    return params, min_args, len(params)


def parse_kotlin_sig(text: str, name_end: int) -> tuple[list[tuple[str, str]], int, int, str]:
    j = name_end
    while j < len(text) and text[j].isspace():
        j += 1
    if j >= len(text) or text[j] != "(":
        raise ValueError("missing '('")
    close = find_matching(text, j, "(", ")")
    if close < 0:
        raise ValueError("unbalanced parameter list")
    params, min_args, max_args = parse_kotlin_params(text[j + 1 : close])
    after = text[close + 1 :]
    ret_m = re.match(r"\s*:\s*([A-Za-z_]\w*\??)", after)
    ret = ret_m.group(1) if ret_m else "Unit"
    return params, min_args, max_args, ret


def extract_class_block(masked: str, header_pattern: str) -> tuple[str, int] | None:
    m = re.search(header_pattern, masked)
    if not m:
        return None
    open_idx = masked.find("{", m.end() - 1)
    if open_idx < 0:
        return None
    close = find_matching(masked, open_idx, "{", "}")
    if close < 0:
        return None
    return masked[open_idx + 1 : close], m.start()


def count_call_args(masked: str, open_paren: int) -> tuple[str, int] | None:
    close = find_matching(masked, open_paren, "(", ")")
    if close < 0:
        return None
    inner = masked[open_paren + 1 : close]
    if not inner.strip():
        return inner, 0
    return inner, len(split_top_level(inner))


def eval_kotlin_int(expr: str) -> int:
    expr = expr.strip()
    while expr.startswith("(") and expr.endswith(")"):
        inner = expr[1:-1].strip()
        if find_matching(expr, 0, "(", ")") != len(expr) - 1:
            break
        expr = inner
    m = re.fullmatch(r"(\d+)\s+shl\s+(\d+)", expr)
    if m:
        return int(m.group(1)) << int(m.group(2))
    m = re.fullmatch(r"0x[0-9a-fA-F]+|\d+", expr)
    if m:
        return int(expr, 0)
    raise ValueError(f"unsupported Kotlin int expression: {expr!r}")


def eval_blood_u32(expr: str) -> int:
    expr = expr.split("//", 1)[0].strip()
    expr = re.sub(r"\b(\d+)u32\b", r"\1", expr)
    m = re.fullmatch(r"(\d+)\s*<<\s*(\d+)", expr)
    if m:
        return int(m.group(1)) << int(m.group(2))
    m = re.fullmatch(r"0x[0-9a-fA-F]+|\d+", expr)
    if m:
        return int(expr, 0)
    raise ValueError(f"unsupported Blood u32 expression: {expr!r}")


def parse_blood_btn_bits(path: Path) -> dict[str, int]:
    bits: dict[str, int] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        m = re.match(r"\s*pub\s+const\s+(BTN_\w+)\s*:\s*u32\s*=\s*(.+)$", line)
        if m:
            bits[m.group(1)] = eval_blood_u32(m.group(2))
    return bits


def parse_kotlin_int_consts(text: str, prefix: str) -> dict[str, int]:
    vals: dict[str, int] = {}
    for m in re.finditer(
        rf"\bconst\s+val\s+({prefix}\w+)\s*(?::\s*\w+\s*)?=\s*([^\n]+)", text
    ):
        vals[m.group(1)] = eval_kotlin_int(m.group(2))
    return vals


def kotlin_jni_type(typ: str) -> str:
    base = typ[:-1] if typ.endswith("?") else typ
    mapping = {
        "Unit": "void",
        "Int": "jint",
        "Long": "jlong",
        "Boolean": "jboolean",
        "String": "jstring",
        "ByteArray": "jbyteArray",
        "IntArray": "jintArray",
        "ShortArray": "jshortArray",
    }
    if base not in mapping:
        raise ValueError(f"unsupported Kotlin type for JNI: {typ!r}")
    return mapping[base]


def parse_kotlin_native_core(masked: str) -> tuple[dict, set[str], dict]:
    block_res = extract_class_block(masked, r"\bobject\s+NativeCore\b[^{]*\{")
    if block_res is None:
        raise ValueError("NativeCore object block not found")
    block, _ = block_res
    all_funs: dict[str, tuple[int, int]] = {}
    native_sigs: dict[str, tuple[str, list[str]]] = {}
    for m in re.finditer(r"\bfun\s+(\w+)\b", block):
        name = m.group(1)
        prefix = block[max(0, m.start() - 20) : m.start()]
        try:
            params, min_a, max_a, ret = parse_kotlin_sig(block, m.end())
        except ValueError as exc:
            raise ValueError(f"NativeCore.{name}: {exc}") from exc
        all_funs[name] = (min_a, max_a)
        if "external" in prefix:
            try:
                param_types = [kotlin_jni_type(t) for _, t in params]
                ret_jni = kotlin_jni_type(ret)
            except ValueError as exc:
                raise ValueError(f"NativeCore.{name}: {exc}") from exc
            native_sigs[name] = (ret_jni, param_types)
    consts = set(re.findall(r"\bconst\s+val\s+(\w+)", block))
    props = set(re.findall(r"\bval\s+(\w+)", block)) - consts
    members = set(all_funs) | consts | props
    return native_sigs, members, all_funs


def parse_kotlin_dust_core(masked: str) -> tuple[dict[str, tuple[int, int]], set[str]]:
    block_res = extract_class_block(masked, r"\bclass\s+DustCore\b[^{]*\{")
    if block_res is None:
        raise ValueError("DustCore class block not found")
    block, _ = block_res
    funs: dict[str, tuple[int, int]] = {}
    for m in re.finditer(r"\bfun\s+(\w+)\b", block):
        name = m.group(1)
        try:
            _, min_a, max_a, _ = parse_kotlin_sig(block, m.end())
        except ValueError as exc:
            raise ValueError(f"DustCore.{name}: {exc}") from exc
        funs[name] = (min_a, max_a)
    return funs, set(funs)


def parse_c_params(params_str: str) -> list[str]:
    types: list[str] = []
    for raw in split_top_level(params_str):
        p = re.sub(r"\s+", " ", raw.strip())
        if not p:
            continue
        m = re.match(r"^(?:const\s+)?([A-Za-z_]\w*)\s*(\*)?\s*(\w+)?$", p)
        if not m:
            raise ValueError(f"cannot parse C parameter: {raw!r}")
        base = m.group(1)
        ptr = "*" if m.group(2) else ""
        types.append(base + ptr)
    return types


def parse_jni_functions(masked: str, group: str) -> tuple[dict[str, tuple[str, list[str]]], set[str]]:
    decls: dict[str, tuple[str, list[str]]] = {}
    all_java_names: set[str] = set()
    for m in re.finditer(r"JNIEXPORT\s+([A-Za-z_]\w*)\s+JNICALL\s+(Java_\w+)\s*\(", masked):
        ret, name = m.group(1), m.group(2)
        all_java_names.add(name)
        open_paren = masked.find("(", m.end() - 1)
        close = find_matching(masked, open_paren, "(", ")")
        if close < 0:
            fail(group, f"unbalanced parameter list for {name}")
            continue
        try:
            params = parse_c_params(masked[open_paren + 1 : close])
        except ValueError as exc:
            fail(group, f"{name}: {exc}")
            continue
        rest = masked[close + 1 :].lstrip()
        if not (rest.startswith("{") or rest.startswith(";")) or rest.startswith(".."):
            fail(group, f"expected '{{' or ';' after {name}")
            continue
        decls[name] = (ret, params)
    return decls, all_java_names


def check_required_files() -> bool:
    required = [
        ANDROID_DIR / "README.md",
        ANDROID_DIR / "build.gradle.kts",
        ANDROID_DIR / "settings.gradle.kts",
        ANDROID_DIR / "gradle.properties",
        APP_GRADLE,
        MANIFEST,
        RES_DIR / "values" / "colors.xml",
        RES_DIR / "values" / "strings.xml",
        RES_DIR / "values" / "themes.xml",
        RES_DIR / "drawable" / "ic_launcher_foreground.xml",
        RES_DIR / "drawable" / "ic_launcher_background.xml",
        RES_DIR / "mipmap-anydpi-v26" / "ic_launcher.xml",
        RES_DIR / "mipmap-anydpi-v26" / "ic_launcher_round.xml",
        MAIN_ACTIVITY,
        EMULATOR_HOST,
        NATIVE_CORE_KT,
        DUST_JNI_C,
        DUST_JNI_H,
        JNI_DIR / "build_test.sh",
        COMMON_API,
        CABI_LIB,
        CABI_PACKAGE,
    ]
    missing = [str(p.relative_to(BLOOD_DIR)) for p in required if not p.is_file()]
    if missing:
        fail("required files", "missing: " + ", ".join(missing))
        return False
    ok(f"required files ({len(required)} present)")
    return True


def check_manifest_gradle() -> None:
    group = "manifest/gradle"
    try:
        root = ET.parse(MANIFEST).getroot()
    except ET.ParseError as exc:
        fail(group, f"AndroidManifest.xml does not parse: {exc}")
        return
    if root.tag != "manifest":
        fail(group, f"manifest root is <{root.tag}>, expected <manifest>")
        return

    gradle = APP_GRADLE.read_text(encoding="utf-8")

    def gradle_str(key: str) -> str | None:
        m = re.search(rf'\b{key}\s*=\s*"([^"]+)"', gradle)
        return m.group(1) if m else None

    def gradle_int(key: str) -> int | None:
        m = re.search(rf"\b{key}\s*=\s*(\d+)", gradle)
        return int(m.group(1)) if m else None

    namespace = gradle_str("namespace")
    app_id = gradle_str("applicationId")
    min_sdk = gradle_int("minSdk")
    compile_sdk = gradle_int("compileSdk")
    target_sdk = gradle_int("targetSdk")

    if not namespace:
        fail(group, "app/build.gradle.kts missing namespace")
    if not app_id:
        fail(group, "app/build.gradle.kts missing applicationId")
    if namespace and app_id and namespace != app_id:
        fail(group, f"namespace {namespace!r} != applicationId {app_id!r}")
    if min_sdk is None:
        fail(group, "app/build.gradle.kts missing minSdk")
    elif min_sdk < 28:
        fail(group, f"minSdk {min_sdk} < 28 (Blood android-arm64 requires API 28+)")
    if compile_sdk is not None and min_sdk is not None and compile_sdk < min_sdk:
        fail(group, f"compileSdk {compile_sdk} < minSdk {min_sdk}")
    if target_sdk is not None and min_sdk is not None and target_sdk < min_sdk:
        fail(group, f"targetSdk {target_sdk} < minSdk {min_sdk}")
    if compile_sdk is not None and target_sdk is not None and target_sdk > compile_sdk:
        fail(group, f"targetSdk {target_sdk} > compileSdk {compile_sdk}")

    readme = README.read_text(encoding="utf-8")
    readme_min = re.search(r"\bminSdk\s*=\s*(\d+)", readme)
    if readme_min and min_sdk is not None and int(readme_min.group(1)) != min_sdk:
        fail(
            group,
            f"README minSdk {readme_min.group(1)} != Gradle minSdk {min_sdk}",
        )

    manifest_pkg = root.attrib.get("package")
    if manifest_pkg and namespace and manifest_pkg != namespace:
        fail(group, f"manifest package {manifest_pkg!r} != namespace {namespace!r}")
    if not manifest_pkg and not namespace:
        fail(group, "neither manifest package nor Gradle namespace is set")

    # Kotlin package declarations must match the Gradle namespace.
    for path in (MAIN_ACTIVITY, EMULATOR_HOST, NATIVE_CORE_KT):
        masked_kt, _ = mask_kotlin(path.read_text(encoding="utf-8"))
        pm = re.search(r"^\s*package\s+([\w.]+)", masked_kt, re.M)
        pkg = pm.group(1) if pm else None
        if namespace and pkg != namespace:
            fail(group, f"{path.name} package {pkg!r} != namespace {namespace!r}")

    app = root.find("application")
    if app is None:
        fail(group, "manifest missing <application>")
        return
    activities = app.findall("activity")
    if len(activities) != 1:
        fail(group, f"expected exactly one <activity>, found {len(activities)}")

    expected_activity = f"{namespace}.MainActivity" if namespace else None
    found_main = False
    for act in activities:
        raw_name = act.attrib.get(ANDROID_NS + "name", "")
        if raw_name.startswith("."):
            full_name = (namespace or "") + raw_name
        elif "." not in raw_name and namespace:
            full_name = f"{namespace}.{raw_name}"
        else:
            full_name = raw_name
        if expected_activity and full_name == expected_activity:
            found_main = True
            if act.attrib.get(ANDROID_NS + "exported") != "true":
                fail(group, "MainActivity must be android:exported=\"true\"")
            orientation = act.attrib.get(ANDROID_NS + "screenOrientation", "")
            if "landscape" not in orientation.lower():
                fail(group, f"MainActivity screenOrientation {orientation!r} is not landscape")
            config = act.attrib.get(ANDROID_NS + "configChanges", "")
            if "orientation" not in config.split("|"):
                fail(group, "MainActivity configChanges does not include orientation")
            has_main = has_launcher = False
            for itf in act.findall("intent-filter"):
                actions = [a.attrib.get(ANDROID_NS + "name") for a in itf.findall("action")]
                cats = [c.attrib.get(ANDROID_NS + "name") for c in itf.findall("category")]
                if "android.intent.action.MAIN" in actions:
                    has_main = True
                if "android.intent.category.LAUNCHER" in cats:
                    has_launcher = True
            if not (has_main and has_launcher):
                fail(group, "MainActivity intent-filter missing MAIN/LAUNCHER")
        else:
            fail(group, f"unexpected activity {raw_name!r} (resolved {full_name!r})")
    if expected_activity and not found_main:
        fail(group, f"manifest missing activity {expected_activity!r}")

    main_masked, _ = mask_kotlin(MAIN_ACTIVITY.read_text(encoding="utf-8"))
    if not re.search(r"\bclass\s+MainActivity\b", main_masked):
        fail(group, "MainActivity.kt does not declare class MainActivity")

    if not any(f.startswith(group) for f in FAILURES):
        ok(
            "AndroidManifest.xml parses; package/activity/minSdk/landscape config "
            "consistent with Gradle"
        )


def check_source_sets() -> None:
    group = "gradle sourceSets"
    gradle = APP_GRADLE.read_text(encoding="utf-8")
    dirs = re.findall(r'java\.srcDir\(\s*"([^"]+)"\s*\)', gradle)
    if not dirs:
        fail(group, "app/build.gradle.kts has no java.srcDir(...) entry")
        return
    expected = (JNI_DIR / "kotlin").resolve()
    resolved = [(APP_DIR / d).resolve() for d in dirs]
    if expected not in resolved:
        fail(
            group,
            f"java.srcDir paths {dirs} resolved from {APP_DIR} do not include {expected}",
        )
    if not (JNI_DIR / "kotlin" / "NativeCore.kt").is_file():
        fail(group, f"{expected}/NativeCore.kt missing")
    jni_dirs = re.findall(r'jniLibs\.srcDir\(\s*"([^"]+)"\s*\)', gradle)
    if jni_dirs and (APP_DIR / jni_dirs[0]).resolve() != (APP_DIR / "src/main/jniLibs").resolve():
        fail(group, f"unexpected jniLibs.srcDir {jni_dirs[0]!r}")
    if not FAILURES or not any(f.startswith(group) for f in FAILURES):
        ok("Gradle sourceSets resolve packages/android_jni/kotlin from platform/android/app")


def parse_native_core_and_dust_core() -> tuple[dict, set[str], dict, dict, set[str], str, str]:
    kt_text = NATIVE_CORE_KT.read_text(encoding="utf-8")
    kt_masked, _ = mask_kotlin(kt_text)
    native_sigs, native_members, native_funs = parse_kotlin_native_core(kt_masked)
    dust_funs, dust_members = parse_kotlin_dust_core(kt_masked)
    return (
        native_sigs,
        native_members,
        native_funs,
        dust_funs,
        dust_members,
        kt_masked,
        kt_text,
    )


def check_jni_exports(
    native_sigs: dict[str, tuple[str, list[str]]],
    core_header: Path | None,
) -> None:
    group = "JNI exports"
    c_text = DUST_JNI_C.read_text(encoding="utf-8")
    h_text = DUST_JNI_H.read_text(encoding="utf-8")
    c_masked, c_lex_errs = mask_c(c_text)
    h_masked, h_lex_errs = mask_c(h_text)
    for path, errs in ((DUST_JNI_C, c_lex_errs), (DUST_JNI_H, h_lex_errs)):
        for line, msg in errs:
            fail(group, f"{path.name}:{line}: {msg}")

    c_decls, c_all_java = parse_jni_functions(c_masked, group)
    h_decls, h_all_java = parse_jni_functions(h_masked, group)

    expected_names = {
        name: f"Java_com_torratdev_dust_NativeCore_{name}" for name in native_sigs
    }
    expected_export_set = set(expected_names.values())

    for path, all_java in ((DUST_JNI_C, c_all_java), (DUST_JNI_H, h_all_java)):
        extra = all_java - expected_export_set
        if extra:
            fail(group, f"{path.name} has unexpected Java_ symbols: {sorted(extra)}")

    if set(c_decls) != expected_export_set:
        missing = sorted(expected_export_set - set(c_decls))
        extra = sorted(set(c_decls) - expected_export_set)
        if missing:
            fail(group, f"dust_jni.c missing exports: {missing}")
        if extra:
            fail(group, f"dust_jni.c extra exports: {extra}")
        if not missing and not extra:
            fail(group, "dust_jni.c export names mismatch NativeCore.kt")

    if set(h_decls) != set(c_decls):
        missing = sorted(set(c_decls) - set(h_decls))
        extra = sorted(set(h_decls) - set(c_decls))
        if missing:
            fail(group, f"dust_jni.h missing declarations: {missing}")
        if extra:
            fail(group, f"dust_jni.h extra declarations: {extra}")

    for kotlin_name, (ret_jni, param_types) in native_sigs.items():
        export = expected_names[kotlin_name]
        expected_sig = (ret_jni, ["JNIEnv*", "jobject"] + param_types)
        for path, decls in ((DUST_JNI_C, c_decls), (DUST_JNI_H, h_decls)):
            actual = decls.get(export)
            if actual is not None and actual != expected_sig:
                fail(
                    group,
                    f"{path.name} {export} signature {actual} != expected {expected_sig}",
                )

    if len(native_sigs) != len(c_decls) or len(c_decls) != len(h_decls):
        fail(
            group,
            f"count mismatch: NativeCore.kt={len(native_sigs)}, "
            f"dust_jni.c={len(c_decls)}, dust_jni.h={len(h_decls)}",
        )

    # Cross-check C wrapper calls against packages/cabi exports and optional generated header.
    cabi_exports = set(re.findall(r'@export\("(dust_core_\w+)"\)', CABI_LIB.read_text(encoding="utf-8")))
    cabi_pkg = CABI_PACKAGE.read_text(encoding="utf-8")
    pkg_symbols = set(re.findall(r'"(dust_core_\w+)"', cabi_pkg))
    if cabi_exports and pkg_symbols and cabi_exports != pkg_symbols:
        fail(
            group,
            "packages/cabi exports in lib.blood and package.blood differ: "
            f"{sorted(cabi_exports ^ pkg_symbols)}",
        )
    called = {
        m.group(1) for m in re.finditer(r"\b(dust_core_\w+|blood_\w+)\s*\(", c_masked)
    }
    for name in sorted(n for n in called if n.startswith("dust_core_")):
        if name not in cabi_exports:
            fail(group, f"dust_jni.c calls undeclared C ABI export {name}")
    if core_header and core_header.is_file():
        header_text = core_header.read_text(encoding="utf-8")
        header_syms = set(
            re.findall(r"\b((?:dust_core_\w+|blood_\w+))\s*\(", header_text)
        )
        for name in sorted(called):
            if name not in header_syms:
                fail(group, f"dust_jni.c calls {name} not declared in target/dust_core.h")
        missing_header = cabi_exports - header_syms
        if missing_header:
            fail(
                group,
                f"target/dust_core.h missing cabi exports: {sorted(missing_header)}",
            )

    if not any(f.startswith(group) for f in FAILURES):
        hdr_note = "header, C ABI" if core_header and core_header.is_file() else "header, cabi exports"
        ok(
            f"JNI exports match NativeCore.kt signatures/count ({len(native_sigs)} symbols; {hdr_note})"
        )


def check_kotlin_calls(
    native_members: set[str],
    native_funs: dict[str, tuple[int, int]],
    dust_funs: dict[str, tuple[int, int]],
    dust_members: set[str],
    kt_masked: str,
) -> None:
    group = "Kotlin calls"
    files = [
        (MAIN_ACTIVITY, mask_kotlin(MAIN_ACTIVITY.read_text(encoding="utf-8"))[0]),
        (EMULATOR_HOST, mask_kotlin(EMULATOR_HOST.read_text(encoding="utf-8"))[0]),
    ]

    def check_call(text: str, path: Path, after: int, name: str, sigs: dict, members: set, owner: str) -> None:
        if name not in members:
            fail(group, f"{path.name}: unknown {owner}.{name}")
            return
        j = after
        while j < len(text) and text[j].isspace():
            j += 1
        if j < len(text) and text[j] == "(":
            if name not in sigs:
                fail(group, f"{path.name}: {owner}.{name} is not callable")
                return
            res = count_call_args(text, j)
            if res is None:
                fail(group, f"{path.name}: unbalanced call to {owner}.{name}")
                return
            _, argc = res
            min_a, max_a = sigs[name]
            if argc < min_a or argc > max_a:
                fail(
                    group,
                    f"{path.name}: {owner}.{name} called with {argc} args, "
                    f"expected {min_a}..{max_a}",
                )
        elif name not in members:
            fail(group, f"{path.name}: unknown {owner}.{name}")

    # NativeCore references in host files and inside NativeCore.kt itself.
    for path, masked in files + [(NATIVE_CORE_KT, kt_masked)]:
        for m in re.finditer(r"\bNativeCore\.(\w+)", masked):
            check_call(
                masked,
                path,
                m.end(),
                m.group(1),
                native_funs,
                native_members,
                "NativeCore",
            )

    # DustCore static and instance calls in the host files.
    for path, masked in files:
        for m in re.finditer(r"\bDustCore\.(\w+)", masked):
            check_call(
                masked,
                path,
                m.end(),
                m.group(1),
                dust_funs,
                dust_members,
                "DustCore",
            )
        vars_typed = set(re.findall(r"\b(\w+)\s*:\s*DustCore\??\b", masked))
        vars_assigned = set(
            re.findall(r"\b(\w+)\s*=\s*DustCore\.create\s*\(", masked)
        )
        for var in sorted(vars_typed | vars_assigned):
            for m in re.finditer(
                rf"\b{re.escape(var)}\s*(\?\.|\.)\s*(\w+)", masked
            ):
                check_call(
                    masked,
                    path,
                    m.end(),
                    m.group(2),
                    dust_funs,
                    dust_members,
                    f"DustCore({var})",
                )

    if not any(f.startswith(group) for f in FAILURES):
        ok("MainActivity/EmulatorHost NativeCore/DustCore calls exist with valid arity")


def check_persistence() -> None:
    group = "persistence"
    host_text = EMULATOR_HOST.read_text(encoding="utf-8")
    host_masked, _ = mask_kotlin(host_text)
    main_text = MAIN_ACTIVITY.read_text(encoding="utf-8")
    main_masked, _ = mask_kotlin(main_text)
    readme = README.read_text(encoding="utf-8")

    # No external/shared storage APIs in the Android host.
    for path, masked in ((EMULATOR_HOST, host_masked), (MAIN_ACTIVITY, main_masked)):
        for needle in (
            "getExternalFilesDir",
            "getExternalCacheDir",
            "getExternalStorageDirectory",
            "getExternalStoragePublicDirectory",
            "MediaStore",
            "WRITE_EXTERNAL_STORAGE",
            "READ_EXTERNAL_STORAGE",
        ):
            if needle in masked:
                fail(group, f"{path.name} uses non-app-private storage API {needle!r}")

    if not re.search(r"EmulatorHost\([^)]*\bfilesDir\b", main_masked):
        fail(group, "MainActivity does not pass filesDir to EmulatorHost(...)")

    if not re.search(r'File\(\s*filesDir\s*,\s*"states"\s*\)', host_text):
        fail(group, 'EmulatorHost does not create filesDir/states (File(filesDir, "states"))')
    for needle in ('"states"', '".sav"', '".state"', "quicksave", "slot-", '".tmp"'):
        if needle not in host_text:
            fail(group, f"EmulatorHost missing storage/path literal {needle}")
    if not re.search(r"\bval\s+batteryPath\b", host_masked):
        fail(group, "EmulatorHost does not expose batteryPath")
    if not re.search(r"\bFile\(\s*filesDir\s*,", host_text):
        fail(group, "battery sidecar is not derived under filesDir")

    # Required persistence methods and signatures on EmulatorHost.
    block_res = extract_class_block(host_masked, r"\bclass\s+EmulatorHost\b[^{]*\{")
    if block_res is None:
        fail(group, "EmulatorHost class block not found")
        return
    block, _ = block_res
    funcs: dict[str, tuple[list[tuple[str, str]], int, int, str]] = {}
    for m in re.finditer(r"\bfun\s+(\w+)\b", block):
        try:
            funcs[m.group(1)] = parse_kotlin_sig(block, m.end())
        except ValueError as exc:
            fail(group, f"EmulatorHost.{m.group(1)} signature parse failed: {exc}")
    expected_methods = {
        "saveState": (1, "slot", "Int", "Result"),
        "loadState": (1, "slot", "Int", "Result"),
        "deleteState": (1, "slot", "Int", "Result"),
        "flushBattery": (0, None, None, "Result"),
    }
    for name, (argc, arg_name, arg_type, ret) in expected_methods.items():
        if name not in funcs:
            fail(group, f"EmulatorHost.{name} method missing")
            continue
        params, min_a, max_a, actual_ret = funcs[name]
        if argc == 0:
            if params or actual_ret != ret:
                fail(
                    group,
                    f"EmulatorHost.{name} signature mismatch: params={params}, ret={actual_ret}",
                )
        else:
            if (
                len(params) != argc
                or params[0][0] != arg_name
                or params[0][1] != arg_type
                or actual_ret != ret
            ):
                fail(
                    group,
                    f"EmulatorHost.{name} signature mismatch: params={params}, ret={actual_ret}",
                )

    # All DustCore battery/savestate API names used by the host must be resolved
    # against NativeCore.kt's DustCore wrapper and arity-checked below.
    typed_vars = set(re.findall(r"\b(\w+)\s*:\s*DustCore\b", host_masked))
    called: set[str] = set()
    for var in typed_vars:
        called.update(re.findall(rf"\b{re.escape(var)}\s*\.\s*(\w+)\s*\(", host_masked))
    required_dust_calls = {
        "backupKind",
        "setBackup",
        "batterySize",
        "readBattery",
        "writeBattery",
        "saveState",
        "loadState",
    }
    missing_calls = sorted(required_dust_calls - called)
    if missing_calls:
        fail(
            group,
            "EmulatorHost missing DustCore persistence calls on typed DustCore values: "
            f"{missing_calls}",
        )

    # Atomic write (temp + fsync + rename) and periodic/final flush wiring.
    if "FileOutputStream" not in host_masked:
        fail(group, "EmulatorHost missing FileOutputStream for atomic writes")
    if not re.search(r"\.fd\.sync\(\)", host_masked):
        fail(group, "EmulatorHost atomic write does not fsync the temp file")
    if "Files.move" not in host_masked or "StandardCopyOption.ATOMIC_MOVE" not in host_masked:
        fail(group, "EmulatorHost atomic write does not use Files.move(ATOMIC_MOVE)")
    if "StandardCopyOption.REPLACE_EXISTING" not in host_masked:
        fail(group, "EmulatorHost atomic write does not replace target")
    if not re.search(r"const\s+val\s+BATTERY_AUTOSAVE_FRAMES\s*=\s*60L", host_masked):
        fail(group, "EmulatorHost missing BATTERY_AUTOSAVE_FRAMES = 60L")
    if not re.search(r"%\s*BATTERY_AUTOSAVE_FRAMES", host_masked):
        fail(group, "EmulatorHost does not gate autosave on BATTERY_AUTOSAVE_FRAMES")
    if len(re.findall(r"\bflushBatteryOnEmulator\s*\(", host_masked)) < 4:
        fail(group, "EmulatorHost missing periodic/final/flushBattery flush call sites")

    # MainActivity lifecycle pause flush and quick save/load triggers.
    def fun_body(masked: str, name: str) -> str | None:
        m = re.search(rf"\bfun\s+{re.escape(name)}\b", masked)
        if not m:
            return None
        open_idx = masked.find("{", m.end())
        if open_idx < 0:
            return None
        close = find_matching(masked, open_idx, "{", "}")
        if close < 0:
            return None
        return masked[open_idx + 1 : close]

    pause_body = fun_body(main_masked, "onPause")
    if pause_body is None:
        fail(group, "MainActivity.onPause not found")
    elif "flushBattery" not in pause_body:
        fail(group, "MainActivity.onPause does not call flushBattery()")

    for trigger in ("KEYCODE_VOLUME_UP", "KEYCODE_VOLUME_DOWN", "saveState", "loadState"):
        if trigger not in main_masked:
            fail(group, f"MainActivity missing quick save/load trigger symbol {trigger}")
    if "statusView" not in main_masked or "TextView" not in main_masked:
        fail(group, "MainActivity missing status TextView")
    if "androidx." in main_masked or "androidx." in host_masked:
        fail(group, "Android host must stay on classic Views without AndroidX")

    # README must document app-private paths, autosave/exit flush, and unverified limits.
    for needle in (
        "filesDir/states/quicksave.state",
        "filesDir/states/slot-<N>.state",
        "filesDir/<sanitized-rom-stem>.sav",
        "flushBattery()",
        "ATOMIC_MOVE",
        "verified on an Android device",
        "onPause()",
    ):
        if needle not in readme:
            fail(group, f"README missing persistence documentation: {needle!r}")

    if not any(f.startswith(group) for f in FAILURES):
        ok(
            "app-private states/*.state and <rom>.sav persistence, battery API calls, "
            "atomic temp+rename flush, lifecycle/quick controls, README docs"
        )


def check_screenshots() -> None:
    group = "screenshots"
    host_text = EMULATOR_HOST.read_text(encoding="utf-8")
    host_masked, _ = mask_kotlin(host_text)
    main_text = MAIN_ACTIVITY.read_text(encoding="utf-8")
    main_masked, _ = mask_kotlin(main_text)
    readme = README.read_text(encoding="utf-8")

    def fun_body(masked: str, name: str) -> str | None:
        m = re.search(rf"\bfun\s+{re.escape(name)}\b", masked)
        if not m:
            return None
        open_idx = masked.find("{", m.end())
        if open_idx < 0:
            return None
        close = find_matching(masked, open_idx, "{", "}")
        if close < 0:
            return None
        return masked[open_idx + 1 : close]

    if not re.search(r'File\(\s*filesDir\s*,\s*"screenshots"\s*\)', host_text):
        fail(group, 'EmulatorHost does not create filesDir/screenshots (File(filesDir, "screenshots"))')
    if not re.search(r"\bval\s+screenshotsDir\s*=\s*File\(\s*filesDir\s*,", host_masked):
        fail(group, "EmulatorHost does not expose screenshotsDir under filesDir")
    if "File(screenshotsDir, screenshotFileName())" not in host_masked:
        fail(group, "captureScreenshot does not write under screenshotsDir")

    # Filename safety: sanitized ROM stem + timestamp + .png.
    stem_body = fun_body(host_masked, "sanitizedStem")
    if stem_body is None:
        fail(group, "EmulatorHost.sanitizedStem not found")
    else:
        if "Regex(" not in stem_body or ".replace(" not in stem_body:
            fail(group, "sanitizedStem does not replace unsafe filename characters")
    if 'Regex("[^A-Za-z0-9_-]")' not in host_text:
        fail(group, "sanitizedStem missing [A-Za-z0-9_-] sanitization regex")
    if '"game"' not in host_text and "game" not in stem_body:
        fail(group, "sanitizedStem missing empty-stem fallback")
    if not re.search(
        r'fun\s+batteryFileName\s*\([^)]*\)\s*:\s*String\s*=\s*sanitizedStem\s*\([^)]*\)\s*\+\s*"\.sav"',
        host_text,
    ):
        fail(group, "batteryFileName does not reuse sanitizedStem")
    if not re.search(r"\bromStem\s*=\s*sanitizedStem\(\s*romName\s*\)", host_masked):
        fail(group, "EmulatorHost does not derive romStem via sanitizedStem(romName)")
    name_body = fun_body(host_masked, "screenshotFileName")
    if name_body is None:
        fail(group, "EmulatorHost.screenshotFileName not found")
    else:
        for needle in ("SimpleDateFormat", "Date"):
            if needle not in name_body:
                fail(group, f"screenshotFileName missing {needle}")
    if "$romStem" not in host_text:
        fail(group, "screenshotFileName does not use sanitized romStem")
    if '"yyyyMMdd-HHmmss-SSS"' not in host_text:
        fail(group, "screenshot filename missing timestamp format yyyyMMdd-HHmmss-SSS")
    if ".png" not in host_text:
        fail(group, "screenshot filename missing .png extension")

    # captureScreenshot(): Result<String>, managed through emulator + background encode.
    block_res = extract_class_block(host_masked, r"\bclass\s+EmulatorHost\b[^{]*\{")
    if block_res is None:
        fail(group, "EmulatorHost class block not found")
        return
    block, _ = block_res
    sig = None
    for m in re.finditer(r"\bfun\s+(\w+)\b", block):
        if m.group(1) == "captureScreenshot":
            try:
                sig = parse_kotlin_sig(block, m.end())
            except ValueError as exc:
                fail(group, f"EmulatorHost.captureScreenshot signature parse failed: {exc}")
            break
    if sig is None:
        fail(group, "EmulatorHost.captureScreenshot() method missing")
    else:
        params, min_a, max_a, ret = sig
        if params or ret != "Result":
            fail(
                group,
                f"EmulatorHost.captureScreenshot signature mismatch: params={params}, ret={ret}",
            )

    capture_body = fun_body(host_masked, "captureScreenshot")
    if capture_body is None:
        fail(group, "captureScreenshot body not found")
    else:
        for needle in (
            "runOnEmulator",
            "copyFramebufferOnEmulator()",
            "screenshotExecutor.submit",
            "screenshotFileName()",
            "screenshotsDir",
            "Result.success",
            "Result.failure",
        ):
            if needle not in capture_body:
                fail(group, f"captureScreenshot missing {needle}")

    copy_body = fun_body(host_masked, "copyFramebufferOnEmulator")
    if copy_body is None:
        fail(group, "copyFramebufferOnEmulator not found")
    else:
        for needle in ("framePixels", "frameWidth", "frameHeight", "copyOf()"):
            if needle not in copy_body:
                fail(group, f"copyFramebufferOnEmulator missing {needle}")
        if "surfaceWidth" in copy_body or "surfaceHeight" in copy_body:
            fail(group, "screenshot copy uses SurfaceView dimensions instead of framebuffer layout")
        if not re.search(r"\w+\.copyOf\(\)", copy_body):
            fail(group, "screenshot copy does not defensively copy the framebuffer IntArray")

    encode_body = fun_body(host_masked, "encodeScreenshot")
    if encode_body is None:
        fail(group, "encodeScreenshot not found")
    else:
        for needle in (
            "Bitmap.createBitmap",
            "Bitmap.Config.ARGB_8888",
            "Bitmap.CompressFormat.PNG",
            "setPixels",
            ".compress(",
            ".recycle()",
            "writeBytesAtomic",
            "snapshot.width",
            "snapshot.height",
        ):
            if needle not in encode_body:
                fail(group, f"encodeScreenshot missing {needle}")
        if "surfaceWidth" in encode_body or "surfaceHeight" in encode_body:
            fail(group, "PNG encode uses SurfaceView dimensions instead of framebuffer layout")

    # Framebuffer dimensions must come from the NativeCore-reported layout,
    # and the background executor must be a daemon thread shut down with the host.
    if "framebufferLayout()" not in host_masked:
        fail(group, "EmulatorHost does not read framebuffer layout")
    for needle in (
        "screenWidth = layout.topWidth",
        "topHeight = layout.topHeight",
        "screenHeight = layout.topHeight + layout.bottomHeight",
        "frameWidth = screenWidth",
        "frameHeight = screenHeight",
        "framePixels = argb",
        "runFrame(fb, noAudio)",
    ):
        if needle not in host_masked:
            fail(group, f"EmulatorHost missing framebuffer/layout wiring: {needle}")
    if "Executors.newSingleThreadExecutor" not in host_masked:
        fail(group, "screenshot encoding does not use a background executor")
    if '"dust-screenshot"' not in host_text:
        fail(group, "screenshot executor thread is not named dust-screenshot")
    if "screenshotExecutor.shutdown()" not in host_masked:
        fail(group, "EmulatorHost.destroy does not shut down the screenshot executor")

    # Screenshot methods may only call NativeCore/DustCore members that exist.
    kt_masked, _ = mask_kotlin(NATIVE_CORE_KT.read_text(encoding="utf-8"))
    try:
        _, native_members, native_funs = parse_kotlin_native_core(kt_masked)
        dust_funs, dust_members = parse_kotlin_dust_core(kt_masked)
    except ValueError as exc:
        fail(group, f"cannot parse NativeCore/DustCore for screenshot call checks: {exc}")
    else:
        if "framebufferLayout" not in dust_members:
            fail(group, "DustCore.framebufferLayout missing for screenshot dimensions")
        for owner, members in (("NativeCore", native_members), ("DustCore", dust_members)):
            for m in re.finditer(rf"\b{owner}\.(\w+)", host_masked):
                if m.group(1) not in members:
                    fail(group, f"EmulatorHost references unknown {owner}.{m.group(1)}")

    # MainActivity overlay button + status path, without breaking volume triggers.
    if "Button" not in main_masked:
        fail(group, "MainActivity missing screenshot Button overlay")
    if not re.search(r"shotButton\.setOnClickListener\s*\{[^}]*captureScreenshot\(\)", main_masked):
        fail(group, "MainActivity Shot button does not call captureScreenshot()")
    main_capture = fun_body(main_masked, "captureScreenshot")
    if main_capture is None:
        fail(group, "MainActivity.captureScreenshot not found")
    elif "emulator.captureScreenshot()" not in main_capture:
        fail(group, "MainActivity.captureScreenshot does not call EmulatorHost.captureScreenshot()")
    elif "setStatus(" not in main_capture:
        fail(group, "MainActivity.captureScreenshot does not update status TextView")
    if '"Screenshot: $path"' not in main_text:
        fail(group, "MainActivity status does not show screenshot path")
    for trigger in ("KEYCODE_VOLUME_UP", "KEYCODE_VOLUME_DOWN", "quickSave()", "quickLoad()"):
        if trigger not in main_masked and trigger not in main_text:
            fail(group, f"MainActivity volume quick save/load trigger missing: {trigger}")

    for needle in (
        "filesDir/screenshots/",
        "<sanitized-rom-stem>-<timestamp>.png",
        "captureScreenshot()",
        "Bitmap",
        "PNG",
        "unverified",
    ):
        if needle not in readme:
            fail(group, f"README missing screenshot documentation: {needle!r}")

    if not any(f.startswith(group) for f in FAILURES):
        ok(
            "screenshots/ under filesDir, Bitmap PNG encode, sanitized stem+timestamp names, "
            "emulator snapshot + background encode, Shot button/status, README docs"
        )


def check_btn_bits() -> None:
    group = "BTN bits"
    try:
        common_bits = parse_blood_btn_bits(COMMON_API)
    except ValueError as exc:
        fail(group, f"cannot parse console_api.blood: {exc}")
        return
    if not common_bits:
        fail(group, "no BTN_* constants parsed from console_api.blood")
        return

    main_kt = MAIN_ACTIVITY.read_text(encoding="utf-8")
    masked_main, _ = mask_kotlin(main_kt)
    host_masked, _ = mask_kotlin(EMULATOR_HOST.read_text(encoding="utf-8"))
    try:
        declared = parse_kotlin_int_consts(masked_main, "BTN_")
    except ValueError as exc:
        fail(group, f"MainActivity.kt: {exc}")
        return
    if not declared:
        fail(group, "MainActivity.kt declares no BTN_* constants")
        return
    for name, value in sorted(declared.items()):
        if name not in common_bits:
            fail(group, f"{name} is not declared in console_api.blood")
        elif value != common_bits[name]:
            fail(
                group,
                f"{name} = {value} (bit {value.bit_length() - 1}) != "
                f"console_api.blood value {common_bits[name]}",
            )
    required_buttons = {
        "BTN_A",
        "BTN_B",
        "BTN_X",
        "BTN_Y",
        "BTN_L",
        "BTN_R",
        "BTN_ZL",
        "BTN_ZR",
        "BTN_UP",
        "BTN_DOWN",
        "BTN_LEFT",
        "BTN_RIGHT",
        "BTN_START",
        "BTN_SELECT",
    }
    missing_buttons = sorted(required_buttons - set(declared))
    if missing_buttons:
        fail(group, f"MainActivity.kt missing constants: {missing_buttons}")

    used = set(re.findall(r"\bBTN_\w+\b", masked_main + "\n" + host_masked))
    undeclared_used = sorted(used - set(declared))
    if undeclared_used:
        fail(group, f"input usage references undeclared constants: {undeclared_used}")

    # Validate keyBit() branches use BTN_* and match the documented mappings.
    kb = re.search(r"\bfun\s+keyBit\b[^{]*\{", masked_main)
    mapping: dict[str, str] = {}
    if not kb:
        fail(group, "MainActivity.kt keyBit() not found")
    else:
        open_idx = masked_main.find("{", kb.end() - 1)
        close = find_matching(masked_main, open_idx, "{", "}")
        if close < 0:
            fail(group, "keyBit() body has unbalanced braces")
        else:
            body = masked_main[open_idx + 1 : close]
            for branch in re.finditer(
                r"((?:KeyEvent\.KEYCODE_[A-Z0-9_]+\s*,?\s*)+)->\s*(\w+)", body
            ):
                keys = re.findall(r"KeyEvent\.(KEYCODE_[A-Z0-9_]+)", branch.group(1))
                target = branch.group(2)
                if not target.startswith("BTN_"):
                    fail(group, f"keyBit branch for {keys} maps to non-BTN target {target!r}")
                    continue
                if target not in declared:
                    fail(group, f"keyBit branch maps {keys} to undeclared {target}")
                for key in keys:
                    mapping[key] = target
            expected_mapping = {
                "KEYCODE_X": "BTN_A",
                "KEYCODE_BUTTON_A": "BTN_A",
                "KEYCODE_Z": "BTN_B",
                "KEYCODE_BUTTON_B": "BTN_B",
                "KEYCODE_S": "BTN_X",
                "KEYCODE_BUTTON_X": "BTN_X",
                "KEYCODE_A": "BTN_Y",
                "KEYCODE_BUTTON_Y": "BTN_Y",
                "KEYCODE_Q": "BTN_L",
                "KEYCODE_BUTTON_L1": "BTN_L",
                "KEYCODE_W": "BTN_R",
                "KEYCODE_BUTTON_R1": "BTN_R",
                "KEYCODE_BUTTON_L2": "BTN_ZL",
                "KEYCODE_BUTTON_R2": "BTN_ZR",
                "KEYCODE_DPAD_UP": "BTN_UP",
                "KEYCODE_DPAD_DOWN": "BTN_DOWN",
                "KEYCODE_DPAD_LEFT": "BTN_LEFT",
                "KEYCODE_DPAD_RIGHT": "BTN_RIGHT",
                "KEYCODE_ENTER": "BTN_START",
                "KEYCODE_SPACE": "BTN_START",
                "KEYCODE_BUTTON_START": "BTN_START",
                "KEYCODE_TAB": "BTN_SELECT",
                "KEYCODE_BUTTON_SELECT": "BTN_SELECT",
            }
            for key, expected in expected_mapping.items():
                actual = mapping.get(key)
                if actual != expected:
                    fail(group, f"keyBit mapping {key}: got {actual!r}, expected {expected!r}")
            if len(mapping) < len(expected_mapping):
                fail(group, f"keyBit parsed only {len(mapping)} of {len(expected_mapping)} mappings")

    if not any(f.startswith(group) for f in FAILURES):
        ok(f"BTN_* constants match console_api.blood ({len(declared)} buttons) and keyBit usage")


def check_android_resources() -> None:
    group = "Android resources"
    ref_re = re.compile(r"@(?:([A-Za-z0-9_.]+):)?([a-z]+)/([A-Za-z0-9_.]+)")
    name_re = re.compile(r"^[a-z][a-z0-9_]*$")

    required = [
        RES_DIR / "values" / "colors.xml",
        RES_DIR / "values" / "strings.xml",
        RES_DIR / "values" / "themes.xml",
        RES_DIR / "drawable" / "ic_launcher_foreground.xml",
        RES_DIR / "drawable" / "ic_launcher_background.xml",
        RES_DIR / "mipmap-anydpi-v26" / "ic_launcher.xml",
        RES_DIR / "mipmap-anydpi-v26" / "ic_launcher_round.xml",
    ]
    missing = [str(p.relative_to(ANDROID_DIR)) for p in required if not p.is_file()]
    if missing:
        fail(group, "missing resource files: " + ", ".join(missing))
        return

    # Parse every XML under res/ and collect resource names by type.
    sets: dict[str, set[str]] = {
        "color": set(),
        "string": set(),
        "style": set(),
        "drawable": set(),
        "mipmap": set(),
    }
    color_values: dict[str, str] = {}
    string_values: dict[str, str] = {}
    styles: dict[str, ET.Element] = {}
    parsed: dict[Path, ET.Element] = {}

    for path in sorted(RES_DIR.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(RES_DIR)
        if path.suffix != ".xml":
            fail(group, f"unexpected non-XML resource {rel}")
            continue
        stem = path.name.split(".", 1)[0]
        if not name_re.match(stem):
            fail(group, f"invalid resource file name {rel}")
        try:
            root = ET.parse(path).getroot()
        except ET.ParseError as exc:
            fail(group, f"{rel} does not parse: {exc}")
            continue
        parsed[path] = root
        parts = rel.parts
        if parts[0] == "drawable" or parts[0].startswith("drawable-"):
            sets["drawable"].add(stem)
        elif parts[0] == "mipmap" or parts[0].startswith("mipmap-"):
            sets["mipmap"].add(stem)
        elif parts[0] == "values":
            if root.tag != "resources":
                fail(group, f"{rel} root is <{root.tag}>, expected <resources>")
                continue
            for child in root:
                name = child.attrib.get("name", "")
                tag = child.tag
                valid_name = (
                    re.match(r"^[A-Za-z][A-Za-z0-9_]*$", name)
                    if tag == "style"
                    else name_re.match(name)
                )
                if not valid_name:
                    fail(group, f"{rel} invalid resource name {name!r}")
                    continue
                if tag == "color":
                    if name in color_values:
                        fail(group, f"duplicate color {name!r}")
                    text = (child.text or "").strip()
                    if not re.fullmatch(r"#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?", text):
                        fail(group, f"color {name!r} value {text!r} is not #RRGGBB")
                    color_values[name] = text
                    sets["color"].add(name)
                elif tag == "string":
                    if name in string_values:
                        fail(group, f"duplicate string {name!r}")
                    text = (child.text or "").strip()
                    if not text:
                        fail(group, f"string {name!r} is empty")
                    string_values[name] = text
                    sets["string"].add(name)
                elif tag == "style":
                    if name in styles:
                        fail(group, f"duplicate style {name!r}")
                    styles[name] = child
                    sets["style"].add(name)
                else:
                    fail(group, f"{rel} has unsupported resource <{tag}> {name!r}")
        else:
            fail(group, f"{rel} is outside values/drawable/mipmap resource dirs")

    for rtype, name in (
        ("color", "dust_bg"),
        ("color", "dust_accent"),
        ("color", "dust_text"),
        ("color", "ic_launcher_background"),
        ("string", "app_name"),
        ("style", "AppTheme"),
        ("drawable", "ic_launcher_foreground"),
        ("drawable", "ic_launcher_background"),
        ("mipmap", "ic_launcher"),
        ("mipmap", "ic_launcher_round"),
    ):
        if name not in sets[rtype]:
            fail(group, f"required @{rtype}/{name} missing")

    # Palette matches the desktop/web Dust theme (dark background, blood accent).
    expected_colors = {
        "dust_bg": "#0e1015",
        "dust_surface": "#151922",
        "dust_border": "#2b3245",
        "dust_text": "#e8ecf2",
        "dust_accent": "#d93f48",
        "dust_accent_light": "#ff8a8f",
        "ic_launcher_background": "#0e1015",
    }
    for name, expected in expected_colors.items():
        actual = color_values.get(name, "").lower()
        if actual and actual != expected:
            fail(group, f"color {name} is {actual}, expected Dust palette {expected}")
    if string_values.get("app_name") != "Dust Blood":
        fail(group, f"app_name is {string_values.get('app_name')!r}, expected 'Dust Blood'")

    app_theme = styles.get("AppTheme")
    if app_theme is not None:
        parent = app_theme.attrib.get("parent", "")
        if not re.match(r"^@android:style/Theme\.Material\.NoActionBar(?:\.\w+)*$", parent):
            fail(
                group,
                f"AppTheme parent {parent!r} must be framework Theme.Material.NoActionBar*",
            )
        items: dict[str, str] = {}
        for item in app_theme.findall("item"):
            item_name = item.attrib.get("name", "")
            if not item_name.startswith("android:"):
                fail(
                    group,
                    f"AppTheme item {item_name!r} must use android: framework attribute (no AndroidX)",
                )
            items[item_name] = (item.text or "").strip()
        required_items = {
            "android:windowBackground": "@color/dust_bg",
            "android:colorAccent": "@color/dust_accent",
            "android:statusBarColor": "@color/dust_bg",
            "android:navigationBarColor": "@color/dust_bg",
            "android:windowFullscreen": "true",
            "android:windowNoTitle": "true",
        }
        for item_name, expected in required_items.items():
            actual = items.get(item_name)
            if actual != expected:
                fail(group, f"AppTheme {item_name} is {actual!r}, expected {expected!r}")

    def check_vector(path: Path, rel: str) -> None:
        root = parsed.get(path)
        if root is None:
            return
        if root.tag != "vector":
            fail(group, f"{rel} root is <{root.tag}>, expected <vector>")
            return
        for attr in ("width", "height"):
            val = root.attrib.get(ANDROID_NS + attr, "")
            if not re.fullmatch(r"108(?:\.0+)?dp", val):
                fail(group, f"{rel} android:{attr} is {val!r}, expected 108dp")
        for attr in ("viewportWidth", "viewportHeight"):
            val = root.attrib.get(ANDROID_NS + attr, "")
            try:
                num = float(val)
            except ValueError:
                fail(group, f"{rel} android:{attr} is not numeric: {val!r}")
                continue
            if num != 108.0:
                fail(group, f"{rel} android:{attr} is {val!r}, expected 108")
        paths = root.findall("path")
        if not paths:
            fail(group, f"{rel} has no <path> elements")
        allowed = re.compile(r"^[MmLlHhVvCcSsQqTtAaZz0-9eE+\-.,\s]+$")
        for idx, path_el in enumerate(paths, 1):
            d = path_el.attrib.get(ANDROID_NS + "pathData", "")
            if not d:
                fail(group, f"{rel} path {idx} missing android:pathData")
            elif not allowed.fullmatch(d) or not re.search(r"[Mm]", d) or not re.search(r"[Zz]", d):
                fail(group, f"{rel} path {idx} has malformed pathData")
            fill = path_el.attrib.get(ANDROID_NS + "fillColor", "")
            if not (
                re.fullmatch(r"#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?", fill)
                or (fill.startswith("@color/") and fill[7:] in sets["color"])
            ):
                fail(group, f"{rel} path {idx} android:fillColor {fill!r} is invalid/unresolved")
            alpha = path_el.attrib.get(ANDROID_NS + "fillAlpha")
            if alpha is not None:
                try:
                    a = float(alpha)
                except ValueError:
                    fail(group, f"{rel} path {idx} fillAlpha {alpha!r} is not numeric")
                else:
                    if not 0.0 <= a <= 1.0:
                        fail(group, f"{rel} path {idx} fillAlpha {alpha!r} outside 0..1")

    check_vector(
        RES_DIR / "drawable" / "ic_launcher_foreground.xml",
        "drawable/ic_launcher_foreground.xml",
    )

    bg_root = parsed.get(RES_DIR / "drawable" / "ic_launcher_background.xml")
    if bg_root is not None:
        if bg_root.tag != "shape":
            fail(
                group,
                f"drawable/ic_launcher_background.xml root is <{bg_root.tag}>, expected <shape>",
            )
        else:
            solid = bg_root.find("solid")
            if solid is None:
                fail(group, "drawable/ic_launcher_background.xml missing <solid>")
            else:
                bg_color = solid.attrib.get(ANDROID_NS + "color", "")
                if bg_color != "@color/ic_launcher_background":
                    fail(
                        group,
                        "launcher background <solid> color is "
                        f"{bg_color!r}, expected @color/ic_launcher_background",
                    )

    for name in ("ic_launcher", "ic_launcher_round"):
        rel = f"mipmap-anydpi-v26/{name}.xml"
        root = parsed.get(RES_DIR / "mipmap-anydpi-v26" / f"{name}.xml")
        if root is None:
            continue
        if root.tag != "adaptive-icon":
            fail(group, f"{rel} root is <{root.tag}>, expected <adaptive-icon>")
            continue
        expected_layers = {
            "background": "@drawable/ic_launcher_background",
            "foreground": "@drawable/ic_launcher_foreground",
        }
        for layer, expected in expected_layers.items():
            child = root.find(layer)
            if child is None:
                fail(group, f"{rel} missing <{layer}>")
                continue
            drawable = child.attrib.get(ANDROID_NS + "drawable", "")
            if drawable != expected:
                fail(group, f"{rel} <{layer}> drawable is {drawable!r}, expected {expected!r}")

    def check_refs_in(text: str, where: str) -> None:
        for m in ref_re.finditer(text):
            prefix, rtype, name = m.group(1), m.group(2), m.group(3)
            if prefix == "android":
                continue
            if prefix:
                fail(
                    group,
                    f"{where}: external package resource reference {m.group(0)!r} needs AndroidX/dependency",
                )
                continue
            if rtype not in sets:
                fail(group, f"{where}: unsupported resource reference {m.group(0)!r}")
                continue
            if name not in sets[rtype]:
                fail(group, f"{where}: unresolved resource reference {m.group(0)!r}")

    def walk_refs(elem: ET.Element, where: str) -> None:
        for v in elem.attrib.values():
            check_refs_in(v, where)
        if elem.text and elem.text.strip():
            check_refs_in(elem.text, where)
        for child in elem:
            walk_refs(child, where)

    for path, root in parsed.items():
        walk_refs(root, str(path.relative_to(RES_DIR)))

    try:
        manifest_root = ET.parse(MANIFEST).getroot()
    except ET.ParseError as exc:
        fail(group, f"AndroidManifest.xml does not parse: {exc}")
        manifest_root = None
    if manifest_root is not None:
        walk_refs(manifest_root, "AndroidManifest.xml")
        app = manifest_root.find("application")
        if app is None:
            fail(group, "AndroidManifest.xml missing <application>")
        else:
            expected_app_refs = {
                "label": "@string/app_name",
                "theme": "@style/AppTheme",
                "icon": "@mipmap/ic_launcher",
                "roundIcon": "@mipmap/ic_launcher_round",
            }
            for attr, expected in expected_app_refs.items():
                actual = app.attrib.get(ANDROID_NS + attr, "")
                if actual != expected:
                    fail(
                        group,
                        f"manifest application android:{attr} is {actual!r}, expected {expected!r}",
                    )

    if not any(f.startswith(group) for f in FAILURES):
        ok(
            "res/ XML parses; manifest label/theme/icon/roundIcon refs resolve; "
            "Dust palette, AppTheme (framework Material NoActionBar, fullscreen), "
            "strings, vector drawable and adaptive launcher icons valid"
        )


def check_forbidden_refs() -> None:
    group = "legacy refs"
    forbidden = "Ds" + "Key"
    bad: list[str] = []
    for path in sorted(ANDROID_DIR.rglob("*")):
        if not path.is_file() or path.name in ("README.md", "check_static.py"):
            continue
        if path.suffix not in (".kt", ".kts", ".xml", ".properties", ".c", ".h"):
            continue
        text = path.read_text(encoding="utf-8")
        for lineno, line in enumerate(text.splitlines(), 1):
            if forbidden in line:
                bad.append(f"{path.relative_to(ANDROID_DIR)}:{lineno}")
    if bad:
        fail(group, f"forbidden legacy {forbidden} references: {', '.join(bad)}")
    else:
        ok("no forbidden legacy Rust DsKey references in Android skeleton code")


def check_kotlin_syntax() -> None:
    group = "Kotlin balance"
    checked = 0
    for path in sorted(ANDROID_DIR.rglob("*.kt")) + sorted(ANDROID_DIR.rglob("*.kts")):
        text = path.read_text(encoding="utf-8")
        masked, lex_errs = mask_kotlin(text)
        errs = [f"line {line}: {msg}" for line, msg in lex_errs]
        errs.extend(check_balance(masked, text))
        if errs:
            for err in errs:
                fail(group, f"{path.relative_to(ANDROID_DIR)}: {err}")
        checked += 1
    if checked == 0:
        fail(group, "no Kotlin/Gradle Kotlin files found")
    elif not any(f.startswith(group) for f in FAILURES):
        ok(f"balanced braces/parens/strings/comments in {checked} Kotlin/KTS files")


def check_readme_and_libs() -> None:
    group = "README/libs"
    readme = README.read_text(encoding="utf-8")
    required_strings = [
        "check_static.py",
        "python3 platform/android/check_static.py",
        "minSdk = 28",
        "platform/android/app/src/main/jniLibs/arm64-v8a",
        "libdust_blood_core.so",
        "libdust_jni.so",
        "packages/android_jni/c/dust_jni.c",
        "packages/android_jni/kotlin",
        "target/dust_core.h",
        "blood build dust_cabi",
        "--target android-arm64",
        "aarch64-linux-android28-clang",
        "System.loadLibrary",
        "../../../packages/android_jni/kotlin",
    ]
    for needle in required_strings:
        if needle not in readme:
            fail(group, f"README.md missing documented path/command: {needle!r}")

    # Strings are masked in host_masked, so inspect the original text for loadLibrary order.
    host_text = EMULATOR_HOST.read_text(encoding="utf-8")
    loads = re.findall(r'System\.loadLibrary\(\s*"([^"]+)"\s*\)', host_text)
    expected_loads = ["dust_blood_core", "dust_jni"]
    if loads != expected_loads:
        fail(group, f"EmulatorHost System.loadLibrary order {loads} != {expected_loads}")

    if not any(f.startswith(group) for f in FAILURES):
        ok("README documents cross-compile paths/libs and check_static.py; loadLibrary order")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Run offline static validation checks for the Dust Blood Android host skeleton."
    )
    parser.parse_args()

    if not check_required_files():
        for msg in FAILURES:
            print(f"FAIL: {msg}")
        print(f"\nFAILED: {len(FAILURES)} check(s) failed")
        return 1

    groups = [
        ("manifest/gradle", check_manifest_gradle),
        ("Android resources", check_android_resources),
        ("sourceSets", check_source_sets),
        ("BTN bits", check_btn_bits),
        ("persistence", check_persistence),
        ("screenshots", check_screenshots),
        ("legacy refs", check_forbidden_refs),
        ("Kotlin balance", check_kotlin_syntax),
        ("README/libs", check_readme_and_libs),
    ]

    parse_error = None
    parsed = None
    try:
        parsed = parse_native_core_and_dust_core()
    except Exception as exc:  # noqa: BLE001 - report parse failures clearly
        parse_error = str(exc)
        fail("Kotlin declarations", parse_error)

    if parsed is not None:
        (
            native_sigs,
            native_members,
            native_funs,
            dust_funs,
            dust_members,
            kt_masked,
            _,
        ) = parsed
        check_jni_exports(native_sigs, CORE_HEADER)
        check_kotlin_calls(native_members, native_funs, dust_funs, dust_members, kt_masked)
    else:
        fail("JNI exports", "skipped: NativeCore.kt could not be parsed")
        fail("Kotlin calls", "skipped: NativeCore.kt could not be parsed")

    for _, fn in groups:
        try:
            fn()
        except Exception as exc:  # noqa: BLE001 - report unexpected parser errors clearly
            fail(fn.__name__, f"unexpected error: {exc}")

    # Ensure each check group produced either a PASS or FAIL line.
    # (Checks that add failures do not add a PASS.)
    for msg in FAILURES:
        print(f"FAIL: {msg}")
    for msg in PASSES:
        print(f"PASS: {msg}")

    if FAILURES:
        print(f"\nFAILED: {len(FAILURES)} check(s) failed")
        return 1
    print(f"\nPASS: all {len(PASSES)} static check groups passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
