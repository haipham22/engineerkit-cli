#!/usr/bin/env python3
"""Extract Cargo.toml version and structured CHANGELOG.md release notes for engineerkit-cli."""

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO_VER_RE = re.compile(r'^version\s*=\s*"([^"]+)"', re.MULTILINE)
HEADING_RE = re.compile(r"^##\s+\[?v?([^\s\]\(]+)\]?")
GROUPS = (
    ("feat", "### 🚀 Features"),
    ("fix", "### 🐞 Bug Fixes"),
    ("perf", "### ⚡ Performance"),
    ("refactor", "### ♻️ Refactoring"),
    ("docs", "### 📚 Documentation"),
)


def read_cargo_version(cargo_toml: Path) -> str:
    m = CARGO_VER_RE.search(cargo_toml.read_text(encoding="utf-8"))
    if not m:
        raise ValueError("cannot find version in Cargo.toml")
    return m.group(1).strip()


def extract_changelog_notes(changelog: Path, version: str) -> str:
    if not changelog.is_file():
        return ""
    ver = version.lstrip("v")
    capture, lines = False, []
    for raw in changelog.read_text(encoding="utf-8").splitlines():
        m = HEADING_RE.match(raw)
        if m:
            if capture:
                break
            if m.group(1).strip().lstrip("v") == ver:
                capture = True
            continue
        if capture:
            lines.append(raw)
    return "\n".join(lines).strip()


def fallback_commit_notes(tag: str) -> str:
    prev = subprocess.run(
        ["git", "describe", "--tags", "--abbrev=0", f"{tag}^"],
        capture_output=True, text=True, cwd=ROOT,
    )
    rev_range = f"{prev.stdout.strip()}..HEAD" if prev.returncode == 0 and prev.stdout.strip() else "HEAD"
    log = subprocess.run(["git", "log", "--pretty=format:%s", rev_range], capture_output=True, text=True, cwd=ROOT)
    buckets = {hdr: [] for _, hdr in GROUPS}
    other = []
    for subj in (s.strip() for s in log.stdout.splitlines() if s.strip()):
        matched = False
        for prefix, hdr in GROUPS:
            if subj.startswith(f"{prefix}:") or subj.startswith(f"{prefix}("):
                buckets[hdr].append(f"* {subj}")
                matched = True
                break
        if not matched:
            other.append(f"* {subj}")
    parts = []
    for _, hdr in GROUPS:
        if buckets[hdr]:
            parts.append(f"{hdr}\n\n" + "\n".join(buckets[hdr]))
    if other:
        parts.append("### 🔧 Other Changes\n\n" + "\n".join(other))
    return "\n\n".join(parts).strip()


def main() -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("version")
    p_notes = sub.add_parser("notes")
    p_notes.add_argument("version")
    args = ap.parse_args()

    if args.cmd == "version":
        print(read_cargo_version(ROOT / "Cargo.toml"))
        return 0
    ver = args.version.lstrip("v")
    notes = extract_changelog_notes(ROOT / "CHANGELOG.md", ver) or fallback_commit_notes(f"v{ver}")
    print(notes)
    return 0


if __name__ == "__main__":
    sys.exit(main())
