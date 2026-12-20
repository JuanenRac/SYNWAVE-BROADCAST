#!/usr/bin/env python3
# =============================================================================
# SYNWAVE - tools/synwave_ci_validate.py
# Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
# GPL-3.0-or-later - see LICENSE
# =============================================================================
# CANONICAL in SYNWAVE-DOCS; the other repositories carry a copy written by
# SYNWAVE-DOCS/tools/sync_ci_tools.py. Edit the rule there, then run that script.
"""Dependency-free baseline of one SYNWAVE repository.

The manifest is well formed, every place that restates the version agrees with it, the eight README files have the same structure, their repository tree
names every versioned first-level entry, local links resolve and every JSON and SVG file parses. It builds nothing.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
READMES = ("README.md", "README_spa.md", "README_deu.md", "README_fra.md", "README_ita.md", "README_jpn.md", "README_zho.md", "README_por.md")
REQUIRED_DOCUMENTS = READMES + ("CHANGELOG.md", "LICENSE", "SECURITY.md", "CONTRIBUTING.md")
MANIFEST_KEYS = ("schema_version", "ecosystem", "name", "version", "role", "stack", "technologies", "deployment_target", "maturity", "evidence",
                 "family", "parent", "native_version", "build", "notes")
MATURITY = {"scaffolding", "functional", "established", "production"}
SKIPPED = {".git", "node_modules", "build", "dist", "target", "__pycache__", ".gradle", "managed_components"}
LINK = re.compile(r"(?<!!)\[[^\]]*\]\(([^)\s]+)\)|<(?:img|a)\s[^>]*?(?:src|href)=\"([^\"]+)\"")


def files() -> list[Path]:
    """The versioned files and the new ones git would take; every file when there is no git checkout."""
    try:
        listed = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
                                capture_output=True, check=True).stdout.decode("utf-8")
        found = [ROOT / name for name in listed.split("\0") if name]
    except (OSError, subprocess.CalledProcessError):
        found = [p for p in ROOT.rglob("*") if p.is_file()]
    return [p for p in found if p.is_file() and not SKIPPED.intersection(p.relative_to(ROOT).parts)]


def version_claims(version: str) -> list[tuple[str, str]]:
    """(file, version it states) for every manifest of a build system that carries its own copy."""
    out: list[tuple[str, str]] = []

    def take(relative: str, pattern: str) -> None:
        path = ROOT / relative
        if path.is_file():
            match = re.search(pattern, path.read_text(encoding="utf-8"), re.MULTILINE)
            out.append((relative, match.group(1) if match else "<none>"))

    take("CHANGELOG.md", r"^## \[(\d+\.\d+\.\d+)\]")
    take("pyproject.toml", r'^version\s*=\s*"([^"]+)"')
    take("Cargo.toml", r'^version\s*=\s*"([^"]+)"')
    take("CMakeLists.txt", r'(?:project\([^)]*?VERSION\s+|set\(PROJECT_VER ")(\d+\.\d+\.\d+)')
    take("app/build.gradle.kts", r'versionName\s*=\s*"([^"]+)"')
    take("wear/build.gradle.kts", r'versionName\s*=\s*"([^"]+)"')
    for package in ("package.json", "typescript/package.json"):
        take(package, r'^\s*"version"\s*:\s*"([^"]+)"')
    for init in [*ROOT.glob("**/src/*/__init__.py"), *ROOT.glob("python/*/__init__.py")]:
        take(init.relative_to(ROOT).as_posix(), r'^__version__\s*=\s*"([^"]+)"')
    return out


def problems() -> list[str]:
    try:
        manifest = json.loads((ROOT / "synwave.project.json").read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        return [f"cannot read synwave.project.json: {error}"]
    missing = [key for key in MANIFEST_KEYS if key not in manifest]
    if missing:
        return [f"manifest lacks: {', '.join(missing)}"]
    found: list[str] = []
    version = str(manifest["version"])
    if manifest["ecosystem"] != "SYNWAVE":
        found.append("manifest ecosystem must be SYNWAVE")
    repository = os.environ.get("GITHUB_REPOSITORY", "").split("/")[-1]
    if repository and manifest["name"] != repository:
        found.append(f"manifest name {manifest['name']} differs from the repository {repository}")
    if not re.fullmatch(r"\d+\.\d+\.\d+(\.\d+)?", version) or manifest["native_version"] != version:
        found.append("version and native_version must be the same MAJOR.MINOR.PATCH")
    if manifest["maturity"] not in MATURITY:
        found.append(f"unknown maturity {manifest['maturity']}")
    found += [f"missing file {name}" for name in REQUIRED_DOCUMENTS if not (ROOT / name).is_file()]
    if found:
        return found
    found += [f"{where} states {value}, the manifest says {version}" for where, value in version_claims(version) if value != version]

    tracked = files()
    first_level = {p.relative_to(ROOT).parts[0] for p in tracked}
    shapes = {}
    for name in READMES:
        text = (ROOT / name).read_text(encoding="utf-8")
        shapes[name] = (len(re.findall(r"^## ", text, re.MULTILINE)), text.count("```"), text.count("\n|"))
        if f"`{version}`" not in text:
            found.append(f"{name} does not state version {version}")
        tree = "".join(re.findall(r"```text\n(.*?)```", text, re.DOTALL))
        lost = sorted(entry for entry in first_level if entry not in tree and not entry.startswith("README_"))
        if lost:
            found.append(f"{name}: repository tree lacks {', '.join(lost)}")
    found += [f"{name} has another structure than README.md" for name, shape in shapes.items() if shape != shapes["README.md"]]

    for path in tracked:
        relative = path.relative_to(ROOT).as_posix()
        if path.suffix == ".md":
            for match in LINK.finditer(path.read_text(encoding="utf-8")):
                target = (match.group(1) or match.group(2)).split("#")[0]
                if target and not re.match(r"(?i)^([a-z]+:|/)", target) and not (path.parent / target).exists():
                    found.append(f"broken link in {relative}: {target}")
        elif path.suffix == ".json" and not path.name.startswith("tsconfig"):
            try:
                json.loads(path.read_text(encoding="utf-8"))
            except json.JSONDecodeError as error:
                found.append(f"{relative} is not valid JSON: {error}")
        elif path.suffix == ".svg":
            try:
                ET.parse(path)
            except ET.ParseError as error:
                found.append(f"{relative} is not valid XML: {error}")
    return found


def main() -> int:
    found = problems()
    for problem in found:
        print(f"CI_VALIDATION=FAIL {problem}", file=sys.stderr)
    if found:
        return 1
    print(f"CI_VALIDATION=PASS project={ROOT.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
