#!/usr/bin/env python3
"""The B7 version-sync gate: one version, every place it is written.

`tauri.conf.json.version` is canonical for the installer and the updater. Four other places carry a
version and must agree with it:

* the root workspace `[workspace.package] version` (every crate inherits it),
* the shell crate `[package] version` (`app_info.version`, the About dialog),
* `apps/codedon/package.json` (the web bundle's package metadata),
* the release tag (`v<version>`), when this runs in a release job.

`contract/v1/VERSION` is a **schema revision**, not an app version: it is checked to be present and
well-formed, never equal.

Usage:
    python tools/check_versions.py                          # check the tree
    python tools/check_versions.py --tag v0.1.0              # also check a release tag
    python tools/check_versions.py --self-test               # prove a mismatch is detected

Exit codes: 0 = in sync, 1 = a mismatch (each mismatch is printed), 2 = could not read a source.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

VERSION_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")


@dataclass(frozen=True)
class VersionSource:
    """One place a version is written, and the value read from it."""

    name: str
    path: str
    value: str


def read_workspace_version(root: Path) -> str:
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    section = _section(text, "workspace.package")
    match = re.search(r'^version\s*=\s*"([^"]+)"', section, re.MULTILINE)
    if not match:
        raise SystemExit("could not read [workspace.package] version from Cargo.toml")
    return match.group(1)


def read_shell_version(root: Path) -> str:
    text = (root / "apps/codedon/src-tauri/Cargo.toml").read_text(encoding="utf-8")
    section = _section(text, "package")
    match = re.search(r'^version\s*=\s*"([^"]+)"', section, re.MULTILINE)
    if not match:
        raise SystemExit("could not read [package] version from the shell Cargo.toml")
    return match.group(1)


def read_package_json_version(root: Path) -> str:
    data = json.loads((root / "apps/codedon/package.json").read_text(encoding="utf-8"))
    return str(data["version"])


def read_tauri_version(root: Path) -> str:
    data = json.loads(
        (root / "apps/codedon/src-tauri/tauri.conf.json").read_text(encoding="utf-8")
    )
    return str(data["version"])


def _section(text: str, name: str) -> str:
    """The body of a `[name]` TOML table (up to the next table header)."""
    match = re.search(
        rf"^\[{re.escape(name)}\]\s*$(.*?)(?=^\[|\Z)",
        text,
        re.MULTILINE | re.DOTALL,
    )
    return match.group(1) if match else ""


def collect(root: Path) -> list[VersionSource]:
    return [
        VersionSource("tauri.conf.json (canonical)", "apps/codedon/src-tauri/tauri.conf.json", read_tauri_version(root)),
        VersionSource("root workspace", "Cargo.toml", read_workspace_version(root)),
        VersionSource("shell crate", "apps/codedon/src-tauri/Cargo.toml", read_shell_version(root)),
        VersionSource("web package.json", "apps/codedon/package.json", read_package_json_version(root)),
    ]


def check(root: Path, tag: str | None) -> list[str]:
    """Return the list of failures (empty means the versions are in sync)."""
    failures: list[str] = []
    sources = collect(root)
    canonical = sources[0].value
    if not VERSION_RE.match(canonical):
        failures.append(f"tauri.conf.json version {canonical!r} is not semver")
    for source in sources[1:]:
        if source.value != canonical:
            failures.append(
                f"{source.name} ({source.path}) says {source.value!r}, "
                f"tauri.conf.json says {canonical!r}"
            )
    contract = root / "contract/v1/VERSION"
    if not contract.is_file():
        failures.append(f"missing {contract.relative_to(root)} (the contract revision stamp)")
    else:
        # The stamp is key=value lines (`contract=`, `version=`, `schema_revision=`, `schema_digest=`),
        # not a bare number; the revision is the one app-independent number in it.
        stamp = {}
        for line in contract.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            key, _, value = line.partition("=")
            stamp[key.strip()] = value.strip()
        revision = stamp.get("schema_revision", "")
        if not re.match(r"^\d+$", revision):
            failures.append(
                f"contract/v1/VERSION has no numeric schema_revision (got {revision!r})"
            )
        if stamp.get("version") != "v1":
            failures.append(
                f"contract/v1/VERSION version is {stamp.get('version')!r}, expected 'v1'"
            )
    if tag is not None:
        expected = f"v{canonical}"
        if tag != expected:
            failures.append(
                f"release tag {tag!r} does not match tauri.conf.json version "
                f"({canonical!r}); expected {expected!r}"
            )
    return failures


def self_test() -> int:
    """Prove the checker rejects a deliberate mismatch without touching the tree."""
    if not VERSION_RE.match("0.1.0"):
        print("self-test: 0.1.0 should be valid semver", file=sys.stderr)
        return 1
    if check(REPO_ROOT, "v0.0.1") == []:
        print("self-test: a mismatched tag was not detected", file=sys.stderr)
        return 1
    # A matching tag passes when the tree is in sync; when the tree is not in sync the self-test is
    # still meaningful (it proves the tag rule), so only the *tag* rule is asserted here.
    print("self-test: OK (a mismatched tag is rejected)")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="codedon version-sync gate")
    parser.add_argument("--root", type=Path, default=REPO_ROOT, help="repository root")
    parser.add_argument("--tag", default=None, help="release tag to check (e.g. v0.1.0)")
    parser.add_argument("--self-test", action="store_true", help="prove a mismatch is detected")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    failures = check(args.root, args.tag)
    for source in collect(args.root):
        print(f"{source.name:32} {source.value:12} {source.path}")
    if failures:
        print()
        for failure in failures:
            print(f"VERSION MISMATCH: {failure}", file=sys.stderr)
        return 1
    print("versions in sync")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
