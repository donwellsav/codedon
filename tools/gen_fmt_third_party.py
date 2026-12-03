#!/usr/bin/env python3
"""Generate the fmt sidecar's THIRD_PARTY.md table (phase B5 gate).

The sidecar has its own `Cargo.lock` and its own workspace, so the root
`tools/gen_third_party.py` cannot see it (it derives the product graph from the root
workspace). This script does the same job for `tools/fmt/`:

  python tools/gen_fmt_third_party.py --write   # rewrite the marked block
  python tools/gen_fmt_third_party.py --check   # fail if the checked-in block is stale

Source of truth is `cargo metadata` for the sidecar (licence, repository, path/registry source), so
the result is derived, never hand-edited. `--offline` is deliberately not forced: CI has the
registry cache from the build step, and a locked metadata read does not resolve new versions.

The vendored craft-* payload is listed separately from the registry closure because the two have
different provenance stories: a vendored crate keeps its `SCRAP-*.md` (source repository, pinned
commit, licence) and cargo-deny checks the same SPDX expression on the registry side.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

MARKER_BEGIN = "<!-- BEGIN GENERATED: fmt third-party -->"
MARKER_END = "<!-- END GENERATED: fmt third-party -->"

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FMT = ROOT / "tools" / "fmt"
MANIFEST = FMT / "Cargo.toml"
DOC = FMT / "THIRD_PARTY.md"


def cargo_metadata(cargo: str) -> dict:
    command = [
        *cargo.split(),
        "metadata",
        "--manifest-path",
        str(MANIFEST),
        "--format-version",
        "1",
        "--locked",
    ]
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        sys.stderr.write(result.stderr)
        raise SystemExit("cargo metadata failed for tools/fmt")
    return json.loads(result.stdout)


def source_label(package: dict) -> str:
    if package.get("source") is None:
        return "path (vendored)"
    source = package["source"]
    if source.startswith("registry+"):
        return "registry"
    if source.startswith("git+"):
        return "git"
    return source


def repository_label(package: dict) -> str:
    repository = package.get("repository")
    return repository if repository else "—"


def render(metadata: dict) -> list[str]:
    packages = sorted(
        metadata["packages"],
        key=lambda package: (package["name"].lower(), package["version"]),
    )
    vendored = [package for package in packages if source_label(package) == "path (vendored)"]
    registry = [package for package in packages if source_label(package) != "path (vendored)"]

    lines: list[str] = []
    lines.append(MARKER_BEGIN)
    lines.append("")
    lines.append(
        f"Generated from `tools/fmt/Cargo.lock` by `python tools/gen_fmt_third_party.py --write` "
        f"({len(packages)} packages: {len(vendored)} vendored path crates + "
        f"{len(registry)} registry/git crates)."
    )
    lines.append("")
    lines.append("## Vendored payload (the craft-* closure)")
    lines.append("")
    lines.append(
        "Each directory under `vendor/` is a verbatim copy made by the library's copy command; its "
        "`SCRAP-*.md` keeps the source repository, the pinned commit and the licence. See "
        "`VENDORING.md` for the scrap-to-directory map."
    )
    lines.append("")
    lines.append("| crate | version | licence | repository |")
    lines.append("| --- | --- | --- | --- |")
    for package in vendored:
        lines.append(
            f"| `{package['name']}` | {package['version']} | "
            f"{package.get('license') or 'see its SCRAP-*.md'} | {repository_label(package)} |"
        )
    lines.append("")
    lines.append("## Registry and git closure")
    lines.append("")
    lines.append(
        "Checked by `cargo deny` against `deny.toml` in the sidecar CI job; the licence column is "
        "each crate's own declared SPDX expression."
    )
    lines.append("")
    lines.append("| crate | version | licence | source |")
    lines.append("| --- | --- | --- | --- |")
    for package in registry:
        lines.append(
            f"| `{package['name']}` | {package['version']} | "
            f"{package.get('license') or 'NOASSERTION'} | {source_label(package)} |"
        )
    lines.append("")
    lines.append(MARKER_END)
    return lines


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate the fmt sidecar THIRD_PARTY.md.")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--write", action="store_true", help="rewrite the marked block in place")
    group.add_argument("--check", action="store_true", help="fail if the block is stale")
    parser.add_argument("--cargo", default=None, help="cargo command (default: $CARGO or cargo)")
    args = parser.parse_args(argv)

    import os

    cargo = args.cargo or os.environ.get("CARGO") or "cargo"
    block = "\n".join(render(cargo_metadata(cargo))) + "\n"

    if not DOC.exists():
        raise SystemExit(f"{DOC} does not exist; create it with the two markers first")
    text = DOC.read_text(encoding="utf-8")
    start = text.find(MARKER_BEGIN)
    end = text.find(MARKER_END)
    if start == -1 or end == -1 or end < start:
        raise SystemExit(f"{DOC} has no generated block markers")
    end += len(MARKER_END)
    updated = text[:start] + block.strip() + text[end:]

    if args.write:
        DOC.write_text(updated, encoding="utf-8")
        print(f"wrote {DOC.relative_to(ROOT)} ({len(updated.splitlines())} lines)")
        return 0

    if updated != text:
        sys.stderr.write(
            "tools/fmt/THIRD_PARTY.md is stale; run "
            "`python tools/gen_fmt_third_party.py --write` and review the diff\n"
        )
        return 1
    print("tools/fmt/THIRD_PARTY.md is current")
    return 0


if __name__ == "__main__":
    sys.exit(main())
