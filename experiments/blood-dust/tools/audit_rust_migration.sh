#!/usr/bin/env bash
# Read-only F5 burn-down audit: Rust footprint vs Blood replacements and
# remaining Rust/oracle dependencies in Blood scripts and CI.
set -u

usage() {
  cat <<'EOF'
usage: tools/audit_rust_migration.sh [--json] [--help]

Read-only audit for the Blood-first desktop migration (F5 Rust retirement).
It never builds, edits, or invokes a compiler.

Reports:
  - Rust/Cargo components (every Cargo.toml found, target/ and .git excluded)
    with .rs file/LOC counts and Cargo.toml counts.
  - Blood packages under experiments/blood-dust/packages with total files,
    .blood files/LOC and `test "` counts.
  - Replacement-domain manifest (ui/desktop, config, saves, hub, debug, gdb,
    control/agent, audio, gamepad/input, log, dialogs, recents, firmware,
    presence, cli, png, gpu, web/wasm, android): package presence, Rust module
    paths from docs/blood-desktop-migration.md and docs parity-area coverage.
  - Remaining Rust references in Blood scripts and Blood CI workflows.
  - Presence/validity of the frozen oracle golden
    (experiments/blood-dust/tools/golden_oracle.json) and warnings.

Options:
  --json    Emit only deterministic JSON (schema dust-rust-migration-audit v1).
  -h, --help  Show this help.

Exit status is 0 for audit findings/warnings; nonzero only when the repository
root (or experiments/blood-dust/packages) is missing.
EOF
}

JSON_MODE=0
for arg in "$@"; do
  case "$arg" in
    -h|--help)
      usage
      exit 0
      ;;
    --json)
      JSON_MODE=1
      ;;
    *)
      echo "audit: warning: unknown option '$arg' ignored" >&2
      ;;
  esac
done

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" 2>/dev/null && pwd || true)"
if [[ -z "$SCRIPT_DIR" ]]; then
  echo "audit: error: cannot resolve script directory" >&2
  exit 1
fi
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../../.." 2>/dev/null && pwd || true)"
if [[ -z "$REPO_ROOT" || ! -d "$REPO_ROOT/experiments/blood-dust/packages" ]]; then
  echo "audit: error: repository root or experiments/blood-dust/packages is missing" >&2
  exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "audit: error: python3 is required to generate the audit (report skipped)" >&2
  exit 0
fi

if ! python3 - "$REPO_ROOT" "$JSON_MODE" <<'PY'
import json
import os
import re
import sys
from pathlib import Path

repo = Path(sys.argv[1]).resolve()
json_mode = sys.argv[2] == "1"
blood_root = repo / "experiments" / "blood-dust"
packages_root = blood_root / "packages"

# Manifest aligned with docs/blood-desktop-migration.md (parity matrix and
# package table). Paths are checked against the tree; presence is factual.
DOMAIN_MANIFEST = [
    {
        "domain": "ui/desktop",
        "packages": ["desktop_ui", "desktop_core", "desktop_console", "desktop_console_ui"],
        "rust_modules": [
            "frontend/desktop/src/ui/window.rs",
            "frontend/desktop/src/ui.rs",
            "frontend/desktop/src/main.rs",
            "frontend/desktop/Cargo.toml",
        ],
        "docs_areas": ["Ventana/UI", "Bucle/pacing"],
    },
    {
        "domain": "config",
        "packages": ["desktop_config"],
        "rust_modules": [
            "frontend/desktop/src/config.rs",
            "frontend/desktop/src/config/setting.rs",
        ],
        "docs_areas": ["Config"],
    },
    {
        "domain": "saves",
        "packages": ["desktop_saves"],
        "rust_modules": [
            "frontend/desktop/src/config/saves.rs",
            "frontend/desktop/src/ui/save_slot_editor.rs",
            "frontend/desktop/src/ui/savestate_editor.rs",
        ],
        "docs_areas": ["Saves/slots", "Savestates"],
    },
    {
        "domain": "hub",
        "packages": ["desktop_hub"],
        "rust_modules": ["frontend/desktop/src/ui/start_hub.rs"],
        "docs_areas": ["Start Hub"],
    },
    {
        "domain": "debug",
        "packages": ["desktop_debug"],
        "rust_modules": [
            "frontend/desktop/src/debug_views",
            "frontend/desktop/src/debug_views.rs",
        ],
        "docs_areas": ["Vistas debug"],
    },
    {
        "domain": "gdb",
        "packages": ["desktop_gdb"],
        "rust_modules": [
            "frontend/desktop/src/emu/gdb_server.rs",
            "frontend/desktop/src/emu/gdb_server",
        ],
        "docs_areas": ["GDB"],
    },
    {
        "domain": "control/agent",
        "packages": [
            "desktop_control",
            "desktop_control_client",
            "desktop_control_client_ipc",
            "desktop_control_cli",
        ],
        "rust_modules": [
            "frontend/desktop/src/emu/agent_host.rs",
            "frontend/agent/Cargo.toml",
            "frontend/agent-grpc/Cargo.toml",
        ],
        "docs_areas": ["Agent"],
    },
    {
        "domain": "audio",
        "packages": ["desktop_audio"],
        "rust_modules": [
            "frontend/desktop/src/audio.rs",
            "frontend/desktop/src/audio/output.rs",
            "frontend/desktop/src/audio/input.rs",
            "frontend/desktop/src/audio/interp.rs",
        ],
        "docs_areas": ["Audio salida/entrada"],
    },
    {
        "domain": "gamepad/input",
        "packages": ["desktop_gamepad", "desktop_input"],
        "rust_modules": [
            "frontend/desktop/src/input.rs",
            "frontend/desktop/src/input/map.rs",
            "frontend/desktop/src/input/trigger.rs",
        ],
        "docs_areas": ["Gamepad", "Teclado/táctil"],
    },
    {
        "domain": "log",
        "packages": ["desktop_log", "desktop_diagnostics"],
        "rust_modules": ["frontend/desktop/src/ui/log.rs"],
        "docs_areas": ["Logging"],
    },
    {
        "domain": "dialogs",
        "packages": ["desktop_dialogs"],
        "rust_modules": [
            "frontend/desktop/src/utils.rs",
            "frontend/desktop/src/ui/config_editor/setting.rs",
        ],
        "docs_areas": ["Ventana/UI"],
    },
    {
        "domain": "recents",
        "packages": ["desktop_recents"],
        "rust_modules": [
            "frontend/desktop/src/config.rs",
            "frontend/desktop/src/ui/start_hub.rs",
        ],
        "docs_areas": ["Start Hub", "Config"],
    },
    {
        "domain": "firmware",
        "packages": ["desktop_firmware"],
        "rust_modules": [
            "frontend/desktop/src/emu/ds_slot_rom.rs",
            "frontend/desktop/src/ui/start_hub.rs",
            "frontend/desktop/src/ui/config_editor.rs",
        ],
        "docs_areas": ["Start Hub", "Consolas"],
    },
    {
        "domain": "presence",
        "packages": ["desktop_presence", "desktop_presence_ipc"],
        "rust_modules": [
            "frontend/desktop/src/ui.rs",
            "frontend/desktop/Cargo.toml",
        ],
        "docs_areas": ["Discord"],
    },
    {
        "domain": "cli",
        "packages": ["desktop_cli"],
        "rust_modules": ["frontend/desktop/src/main.rs"],
        "docs_areas": ["Bench/headless"],
    },
    {
        "domain": "png",
        "packages": ["desktop_png"],
        "rust_modules": [
            "frontend/desktop/src/debug_views/bg_maps_2d.rs",
            "frontend/desktop/src/ui.rs",
            "frontend/desktop/Cargo.toml",
        ],
        "docs_areas": ["Vistas debug", "Agent"],
    },
    {
        "domain": "gpu",
        "packages": ["desktop_gpu", "desktop_gpu_integration"],
        "rust_modules": [
            "frontend/desktop/src/blood_gpu.rs",
            "render/wgpu-2d/Cargo.toml",
            "render/wgpu-3d/Cargo.toml",
            "render/pica200-wgpu/Cargo.toml",
            "render/maxwell-gpu/Cargo.toml",
        ],
        "docs_areas": ["Render DS soft", "Render DS GPU"],
    },
    {
        "domain": "web/wasm",
        "packages": ["desktop_web", "wasm"],
        "rust_modules": [
            "frontend/web/crate/Cargo.toml",
            "frontend/web/crate/src/lib.rs",
            "frontend/web/src/emu/emu.ts",
        ],
        "docs_areas": [],
    },
    {
        "domain": "android",
        "packages": ["android_jni"],
        "rust_modules": [
            "frontend/android/rust/Cargo.toml",
            "frontend/android/rust/src/lib.rs",
        ],
        "docs_areas": [],
    },
]

RUST_REF_RE = re.compile(
    r"(?i)(\bcargo\b|\brustc\b|\brust-bench\b|\bdust-rust-[\w-]+|"
    r"\bfrontend/desktop\b|\bfrontend/android/rust\b|\brust_desktop\w*|"
    r"\bRUST_[A-Z0-9_]+\b|\bRUSTFLAGS\b)"
)


def rel(path):
    try:
        value = path.relative_to(repo).as_posix()
    except ValueError:
        value = path.as_posix()
    return value if value else "."


def line_count(path):
    try:
        with open(path, "r", encoding="utf-8", errors="ignore") as handle:
            return sum(1 for _ in handle)
    except OSError:
        return 0


def read_text(path):
    try:
        return path.read_text(encoding="utf-8", errors="ignore")
    except OSError:
        return ""


def walk_files(base, excluded_dirs):
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(
            d for d in dirnames
            if d not in excluded_dirs and not os.path.islink(os.path.join(dirpath, d))
        )
        for name in sorted(filenames):
            path = Path(dirpath) / name
            if path.is_file() or path.is_symlink():
                yield path


def count_table(rows, right_cols):
    widths = [len(h) for h in rows[0]]
    for row in rows[1:]:
        for idx, cell in enumerate(row):
            widths[idx] = max(widths[idx], len(str(cell)))
    lines = []
    for idx, row in enumerate(rows):
        cells = []
        for col, cell in enumerate(row):
            text = str(cell)
            cells.append(text.rjust(widths[col]) if col in right_cols else text.ljust(widths[col]))
        lines.append("  ".join(cells).rstrip())
        if idx == 0:
            lines.append("  ".join("-" * w for w in widths))
    return lines


# --- Rust/Cargo components -------------------------------------------------
rust_excluded = {"target", ".git", "node_modules"}
manifest_dirs = set()
rs_files = []
for dirpath, dirnames, filenames in os.walk(repo):
    dirnames[:] = sorted(
        d for d in dirnames
        if d not in rust_excluded and not os.path.islink(os.path.join(dirpath, d))
    )
    here = Path(dirpath)
    if "Cargo.toml" in filenames:
        manifest_dirs.add(here)
    for name in sorted(filenames):
        if name.endswith(".rs"):
            rs_files.append(here / name)

component_stats = {}
for directory in manifest_dirs:
    component_stats[directory] = {
        "component": rel(directory),
        "rust_files": 0,
        "rust_loc": 0,
        "cargo_files": 1,
        "cargo_loc": line_count(directory / "Cargo.toml"),
    }

for rs_path in rs_files:
    owner = None
    current = rs_path.parent
    while True:
        if current in manifest_dirs:
            owner = current
            break
        if current == repo or current.parent == current:
            break
        current = current.parent
    if owner is None:
        # Defensive fallback; root workspace Cargo.toml normally owns these.
        owner = repo
        if owner not in component_stats:
            component_stats[owner] = {
                "component": ".",
                "rust_files": 0,
                "rust_loc": 0,
                "cargo_files": 0,
                "cargo_loc": 0,
            }
    component_stats[owner]["rust_files"] += 1
    component_stats[owner]["rust_loc"] += line_count(rs_path)

rust_components = sorted(component_stats.values(), key=lambda item: item["component"])
rust_totals = {
    "components": len(rust_components),
    "rust_files": sum(c["rust_files"] for c in rust_components),
    "rust_loc": sum(c["rust_loc"] for c in rust_components),
    "cargo_files": sum(c["cargo_files"] for c in rust_components),
    "cargo_loc": sum(c["cargo_loc"] for c in rust_components),
}

# --- Blood packages --------------------------------------------------------
package_excluded = {
    "target", ".git", "__pycache__", "build", ".gradle", "node_modules",
}
blood_packages = []
if packages_root.is_dir():
    package_dirs = sorted(
        (p for p in packages_root.iterdir() if p.is_dir() and not p.name.startswith(".")),
        key=lambda p: p.name,
    )
else:
    package_dirs = []

for package_dir in package_dirs:
    files = list(walk_files(package_dir, package_excluded))
    blood_files = [f for f in files if f.suffix == ".blood"]
    blood_loc = 0
    tests = 0
    for blood_file in blood_files:
        text = read_text(blood_file)
        blood_loc += line_count(blood_file)
        tests += text.count('test "')
    blood_packages.append({
        "name": package_dir.name,
        "path": rel(package_dir),
        "files": len(files),
        "blood_files": len(blood_files),
        "blood_loc": blood_loc,
        "tests": tests,
    })

blood_totals = {
    "packages": len(blood_packages),
    "files": sum(p["files"] for p in blood_packages),
    "blood_files": sum(p["blood_files"] for p in blood_packages),
    "blood_loc": sum(p["blood_loc"] for p in blood_packages),
    "tests": sum(p["tests"] for p in blood_packages),
}

# --- Migration docs manifest ----------------------------------------------
docs_path = repo / "docs" / "blood-desktop-migration.md"
doc_areas = []
if docs_path.is_file():
    in_matrix = False
    for line in read_text(docs_path).splitlines():
        if line.startswith("## Matriz de paridad"):
            in_matrix = True
            continue
        if in_matrix and line.startswith("## "):
            break
        if not in_matrix or not line.lstrip().startswith("|"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) < 4:
            continue
        area = cells[0]
        if not area or area == "Área" or re.fullmatch(r"[-: ]+", area):
            continue
        if area not in doc_areas:
            doc_areas.append(area)

domains = []
for item in DOMAIN_MANIFEST:
    present_packages = [
        name for name in item["packages"] if (packages_root / name).is_dir()
    ]
    missing_packages = [
        name for name in item["packages"] if not (packages_root / name).is_dir()
    ]
    status = "present" if present_packages else "not started"
    present_modules = [m for m in item["rust_modules"] if (repo / m).exists()]
    missing_modules = [m for m in item["rust_modules"] if not (repo / m).exists()]
    present_docs_areas = [a for a in item["docs_areas"] if a in doc_areas]
    missing_docs_areas = [a for a in item["docs_areas"] if a not in doc_areas]
    domains.append({
        "domain": item["domain"],
        "status": status,
        "packages": item["packages"],
        "packages_present": present_packages,
        "packages_missing": missing_packages,
        "rust_modules": item["rust_modules"],
        "rust_modules_present": present_modules,
        "rust_modules_missing": missing_modules,
        "docs_areas": item["docs_areas"],
        "docs_areas_present": present_docs_areas,
        "docs_areas_missing": missing_docs_areas,
    })

mapped_areas = []
for item in DOMAIN_MANIFEST:
    for area in item["docs_areas"]:
        if area not in mapped_areas:
            mapped_areas.append(area)
docs_manifest = {
    "path": rel(docs_path),
    "present": docs_path.is_file(),
    "parity_areas": doc_areas,
    "mapped_areas": [a for a in doc_areas if a in mapped_areas],
    "unmapped_areas": [a for a in doc_areas if a not in mapped_areas],
    "unknown_areas": [a for a in mapped_areas if a not in doc_areas],
}

# --- Remaining Rust references in Blood scripts / CI ----------------------
script_excluded = {"target", ".git", "__pycache__", "node_modules"}
script_self = (blood_root / "tools" / "audit_rust_migration.sh").resolve()
script_candidates = []
for path in walk_files(blood_root, script_excluded):
    if path.suffix in {".sh", ".py", ".mjs", ".js"} and path.resolve() != script_self:
        script_candidates.append(path)

workflow_dir = repo / ".github" / "workflows"
ci_candidates = []
if workflow_dir.is_dir():
    for path in sorted(workflow_dir.iterdir(), key=lambda p: p.name):
        if path.is_file() and path.suffix in {".yml", ".yaml"}:
            text = read_text(path)
            if "blood-dust" in text or "blood-bench" in text:
                ci_candidates.append(path)

def scan_refs(paths, kind):
    records = []
    for path in paths:
        text = read_text(path)
        refs = []
        for lineno, line in enumerate(text.splitlines(), start=1):
            if RUST_REF_RE.search(line):
                refs.append({
                    "line": lineno,
                    "text": line.strip()[:240],
                })
        if refs:
            records.append({
                "path": rel(path),
                "kind": kind,
                "ref_count": len(refs),
                "refs": refs,
            })
    return records

script_refs = scan_refs(script_candidates, "blood-script")
ci_refs = scan_refs(ci_candidates, "blood-ci")
matched_refs = sorted(script_refs + ci_refs, key=lambda r: r["path"])
total_refs = sum(r["ref_count"] for r in matched_refs)
remaining_rust = {
    "scan_scope": {
        "blood_scripts": "experiments/blood-dust/**/*.{sh,py,mjs,js} (target/.git excluded)",
        "blood_ci": ".github/workflows/*.{yml,yaml} mentioning blood-dust/blood-bench",
        "pattern": RUST_REF_RE.pattern,
    },
    "script_files_scanned": len(script_candidates),
    "ci_files_scanned": len(ci_candidates),
    "matched_files": len(matched_refs),
    "total_refs": total_refs,
    "oracle_dependency": total_refs > 0,
    "files": matched_refs,
}

# --- Frozen oracle golden --------------------------------------------------
golden_path = blood_root / "tools" / "golden_oracle.json"
golden = {
    "path": rel(golden_path),
    "present": golden_path.is_file(),
    "valid_json": False,
    "schema": None,
    "version": None,
    "frames": None,
    "frozen": None,
    "rom_count": 0,
    "oracle_name": None,
    "oracle_source": None,
    "oracle_binary": None,
    "oracle_sha256": None,
    "verifier_present": (blood_root / "tools" / "verify_oracle.sh").is_file(),
}
golden_parse_error = None
if golden["present"]:
    try:
        data = json.loads(golden_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        golden_parse_error = str(exc)
    else:
        golden["valid_json"] = True
        golden["schema"] = data.get("schema")
        golden["version"] = data.get("version")
        golden["frames"] = data.get("frames")
        roms = data.get("roms")
        golden["rom_count"] = len(roms) if isinstance(roms, dict) else 0
        oracle = data.get("oracle") if isinstance(data.get("oracle"), dict) else {}
        golden["frozen"] = oracle.get("frozen")
        golden["oracle_name"] = oracle.get("name")
        golden["oracle_source"] = oracle.get("source")
        golden["oracle_binary"] = oracle.get("binary")
        golden["oracle_sha256"] = oracle.get("sha256")

# --- Warnings / summary ----------------------------------------------------
warnings = []
if golden["present"]:
    if not golden["valid_json"]:
        warnings.append(
            "frozen oracle golden is present but invalid JSON"
            + (f": {golden_parse_error}" if golden_parse_error else "")
        )
    elif golden["frozen"] is not True:
        warnings.append("frozen oracle golden does not declare oracle.frozen=true")
else:
    warnings.append("frozen oracle golden is missing: " + golden["path"])

if total_refs > 0:
    files_preview = ", ".join(r["path"] for r in matched_refs[:5])
    if len(matched_refs) > 5:
        files_preview += f", +{len(matched_refs) - 5} more"
    warnings.append(
        f"oracle dependency: {total_refs} remaining Rust reference(s) in "
        f"{len(matched_refs)} Blood script/CI file(s) ({files_preview}); "
        "Rust bench/parity/oracle paths are not fully retired"
    )

for domain in domains:
    if domain["status"] == "not started":
        warnings.append(
            "replacement domain not started: " + domain["domain"]
            + " (missing: " + ", ".join(domain["packages_missing"]) + ")"
        )
    elif domain["packages_missing"]:
        warnings.append(
            "replacement domain partially present: " + domain["domain"]
            + " (missing: " + ", ".join(domain["packages_missing"]) + ")"
        )

if not docs_manifest["present"]:
    warnings.append("migration docs not found: " + docs_manifest["path"])

summary = {
    "rust_components": rust_totals["components"],
    "rust_files": rust_totals["rust_files"],
    "rust_loc": rust_totals["rust_loc"],
    "cargo_files": rust_totals["cargo_files"],
    "blood_packages": blood_totals["packages"],
    "blood_blood_files": blood_totals["blood_files"],
    "blood_loc": blood_totals["blood_loc"],
    "blood_tests": blood_totals["tests"],
    "domains_present": sum(1 for d in domains if d["status"] == "present"),
    "domains_not_started": sum(1 for d in domains if d["status"] == "not started"),
    "remaining_rust_refs": total_refs,
    "frozen_oracle_present": bool(golden["present"] and golden["valid_json"]),
    "warnings": len(warnings),
}

report = {
    "schema": "dust-rust-migration-audit",
    "version": 1,
    "rust_components": rust_components,
    "rust_totals": rust_totals,
    "blood_packages": blood_packages,
    "blood_totals": blood_totals,
    "domains": domains,
    "docs_manifest": docs_manifest,
    "remaining_rust": remaining_rust,
    "golden_oracle": golden,
    "warnings": warnings,
    "summary": summary,
}

if json_mode:
    print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    sys.exit(0)

print("Dust Blood-first migration audit (read-only)")
print("Scope: repository tree; target/ and .git/ excluded")
print()

print(f"Rust/Cargo components ({len(rust_components)}):")
rows = [["Component", ".rs files", "Rust LOC", "Cargo.toml", "Cargo LOC"]]
for component in rust_components:
    rows.append([
        component["component"],
        component["rust_files"],
        component["rust_loc"],
        component["cargo_files"],
        component["cargo_loc"],
    ])
rows.append([
    "TOTAL",
    rust_totals["rust_files"],
    rust_totals["rust_loc"],
    rust_totals["cargo_files"],
    rust_totals["cargo_loc"],
])
for line in count_table(rows, {1, 2, 3, 4}):
    print(line)
print()

print(f"Blood packages ({len(blood_packages)}):")
rows = [["Package", "Files", ".blood files", "Blood LOC", "Tests"]]
for package in blood_packages:
    rows.append([
        package["name"],
        package["files"],
        package["blood_files"],
        package["blood_loc"],
        package["tests"],
    ])
rows.append([
    "TOTAL",
    blood_totals["files"],
    blood_totals["blood_files"],
    blood_totals["blood_loc"],
    blood_totals["tests"],
])
for line in count_table(rows, {1, 2, 3, 4}):
    print(line)
print()

print(f"Replacement domains vs migration docs manifest ({len(domains)}):")
rows = [["Domain", "Status", "Blood packages", "Rust mods", "Docs areas"]]
for domain in domains:
    packages = ", ".join(domain["packages_present"]) or "-"
    if domain["packages_missing"]:
        packages += " [missing: " + ", ".join(domain["packages_missing"]) + "]"
    rust_mods = f"{len(domain['rust_modules_present'])}/{len(domain['rust_modules'])}"
    if domain["docs_areas"]:
        docs_areas = f"{len(domain['docs_areas_present'])}/{len(domain['docs_areas'])}"
    else:
        docs_areas = "-"
    rows.append([
        domain["domain"],
        domain["status"],
        packages,
        rust_mods,
        docs_areas,
    ])
for line in count_table(rows, {3, 4}):
    print(line)
print(
    "Docs manifest: "
    f"{len(docs_manifest['parity_areas'])} parity areas parsed from "
    f"{docs_manifest['path']}; mapped {len(docs_manifest['mapped_areas'])}; "
    f"unmapped: {', '.join(docs_manifest['unmapped_areas']) or 'none'}"
)
print()

print("Remaining Rust references in Blood scripts/CI:")
print(
    f"  scanned {remaining_rust['script_files_scanned']} script file(s) and "
    f"{remaining_rust['ci_files_scanned']} CI workflow(s); "
    f"{total_refs} reference(s) in {len(matched_refs)} file(s)"
)
for record in matched_refs:
    print(f"  {record['path']} ({record['ref_count']} refs)")
    for ref in record["refs"][:3]:
        print(f"    {ref['line']}: {ref['text']}")
    if record["ref_count"] > 3:
        print(f"    ... (+{record['ref_count'] - 3} more; use --json for all)")
print(f"  oracle_dependency: {'yes' if remaining_rust['oracle_dependency'] else 'no'}")
print()

print("Frozen oracle golden:")
print(f"  path: {golden['path']}")
if not golden["present"]:
    print("  status: ABSENT")
elif not golden["valid_json"]:
    print("  status: PRESENT but invalid JSON")
else:
    frozen = "true" if golden["frozen"] is True else str(golden["frozen"])
    print(
        f"  status: present, valid JSON; schema={golden['schema']} "
        f"version={golden['version']} frozen={frozen}"
    )
    print(f"  frames={golden['frames']} roms={golden['rom_count']}")
    print(
        "  declared oracle: "
        f"{golden['oracle_name']} ({golden['oracle_source']}) "
        f"binary={golden['oracle_binary']} sha256={golden['oracle_sha256']}"
    )
print(f"  verify_oracle.sh present: {'yes' if golden['verifier_present'] else 'no'}")
print()

print(f"Warnings ({len(warnings)}):")
if warnings:
    for warning in warnings:
        print(f"  - {warning}")
else:
    print("  none")
PY
then
  echo "audit: error: report generation failed" >&2
fi

exit 0
