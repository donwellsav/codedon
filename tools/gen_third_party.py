#!/usr/bin/env python3
"""Generate the machine-maintained half of THIRD_PARTY.md.

`docs/rebuild-core-architecture.md` §12.3 rule 3 requires one row per third-party component in
the shipped tree, with origin, exact version, copyright, licence and any modification. The rows
are derived data (name, version, checksum, licence) so they are generated rather than typed:

  * `Cargo.lock` supplies the exact version and the crates.io tarball SHA-256 checksum;
  * `cargo tree --target <triple> --format "{p}\t{l}"` supplies the packages that are actually in
    the graph for each **shipped** target (Windows x86-64 and macOS arm64), so a crate that is
    only reachable for wasm/UEFI is listed separately and never mistaken for shipped code;
  * `cargo metadata` supplies the declared SPDX licence.

Copyright is not machine-readable from crates.io metadata. It is recorded as
"crate authors (see bundled LICENSE)" except where `COPYRIGHT_OVERRIDES` names a crate whose
bundled licence file has a stable copyright line (the ones the step-1/2/3 audit read by hand).
Nothing here decides *policy*: `deny.toml` is the gate, this file is the audit trail.

Usage:
    python tools/gen_third_party.py                # print the generated tables
    python tools/gen_third_party.py --write        # rewrite the marked block in THIRD_PARTY.md
    python tools/gen_third_party.py --cargo PATH   # cargo not on PATH (Windows local runs)

Exit codes: 0 = generated, 1 = generation failed, 2 = cargo missing.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
LOCK_FILE = REPO_ROOT / "Cargo.lock"
THIRD_PARTY = REPO_ROOT / "THIRD_PARTY.md"
BEGIN = "<!-- BEGIN GENERATED THIRD-PARTY TABLES -->"
END = "<!-- END GENERATED THIRD-PARTY TABLES -->"
SHIPPED_TARGETS = ("x86_64-pc-windows-msvc", "aarch64-apple-darwin")
WORKSPACE_CRATES = {
    "codedon-model",
    "codedon-api",
    "codedon-core",
    "codedond",
    "codedon-storage",
    "codedon-document",
    "codedon-index",
    "codedon-lsp",
    "codedon-terminal",
    "codedon-agents",
    "codedon-mcp",
    "codedon-receipt",
    "codedon-library",
    "codedon-jobs",
    "codedon-dap",
    "codedon-computer",
    "codedon-config",
    "codedon-mcp-host",
    # Phase B7: the platform signature verifier (WinVerifyTrust / SecStaticCode). It is a leaf
    # crate; its `windows-sys`/`security-framework` dependencies are audited here, not as ours.
    "codedon-osverify",
}

#: Crates whose bundled licence carries a stable copyright line, recorded verbatim.
COPYRIGHT_OVERRIDES = {
    "cfg-if": "Copyright (c) 2014 Alex Crichton",
    "getrandom": "Copyright (c) 2018-2026 The rust-random Project Developers",
    "memchr": "Copyright (c) 2015 Andrew Gallant",
    "serde": "crate authors (see bundled LICENSE)",
    "unicode-ident": "Copyright (c) 1991-2023 Unicode, Inc.",
    "uuid": "Copyright (c) 2014 The Rust Project Developers",
    "axum": "crate authors (see bundled LICENSE)",
    "tokio": "Copyright (c) 2023 Tokio Contributors",
    "tracing": "Copyright (c) 2019 Tokio Contributors",
    "tower-http": "crate authors (see bundled LICENSE)",
    "hyper": "Copyright (c) 2014-2025 Sean McArthur",
    "clap": "Copyright (c) 2015-2025 clap-rs contributors",
    "subtle": "Copyright (c) 2016-2024 Isis Agora Lovecruft, Henry de Valence",
    "zeroize": "Copyright (c) 2018-2024 The RustCrypto Project Developers",
    "fs4": "Copyright (c) 2015 Dan Burkert; Copyright (c) 2026 Al Liu",
    "libc": "crate authors (see bundled LICENSE)",
}

PKG_RE = re.compile(r"^(?P<name>\S+) v(?P<version>\S+)(?: \((?P<path>.*)\))?(?:\s+\(proc-macro\))?$")


def find_cargo(explicit: str | None) -> str | None:
    if explicit:
        return explicit
    env_cargo = os.environ.get("CARGO")
    if env_cargo and Path(env_cargo).is_file():
        return env_cargo
    return shutil.which("cargo")


def run(command: list[str]) -> str:
    completed = subprocess.run(
        command,
        cwd=str(REPO_ROOT),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if completed.returncode != 0:
        raise RuntimeError(f"`{' '.join(command)}` failed:\n{completed.stderr.strip()}")
    return completed.stdout


def lock_packages() -> dict[tuple[str, str], dict]:
    with open(LOCK_FILE, "rb") as handle:
        lock = tomllib.load(handle)
    packages: dict[tuple[str, str], dict] = {}
    for package in lock.get("package", []):
        packages[(package["name"], package["version"])] = package
    return packages


def metadata_licences(cargo: str) -> dict[tuple[str, str], str]:
    raw = json.loads(run([cargo, "metadata", "--format-version", "1", "--locked"]))
    licences: dict[tuple[str, str], str] = {}
    for package in raw.get("packages", []):
        licences[(package["name"], package["version"])] = package.get("license") or "UNDECLARED"
    return licences


def target_graph(cargo: str, target: str) -> set[tuple[str, str]]:
    output = run(
        [
            cargo,
            "tree",
            "--target",
            target,
            "--prefix",
            "none",
            "--locked",
            "--format",
            "{p}",
        ]
    )
    found: set[tuple[str, str]] = set()
    for line in output.splitlines():
        match = PKG_RE.match(line.strip())
        if match:
            found.add((match.group("name"), match.group("version")))
    return found


def render_rows(
    packages: dict[tuple[str, str], dict],
    licences: dict[tuple[str, str], str],
    names: set[tuple[str, str]],
    target_note: str,
) -> list[str]:
    rows = ["| Component | Version | Origin | Tarball SHA-256 | Copyright | Licence | Modifications |",
            "| --- | --- | --- | --- | --- | --- | --- |"]
    for name, version in sorted(names, key=lambda item: (item[0].lower(), item[1])):
        package = packages[(name, version)]
        checksum = package.get("checksum")
        if not checksum:
            continue
        copyright_text = COPYRIGHT_OVERRIDES.get(name, "crate authors (see bundled LICENSE)")
        licence = licences.get((name, version), "UNDECLARED")
        rows.append(
            f"| `{name}` | {version} | crates.io ({target_note}) | `{checksum}` | "
            f"{copyright_text} | {licence} | none |"
        )
    return rows


def generate(cargo: str) -> str:
    packages = lock_packages()
    licences = metadata_licences(cargo)
    shipped: set[tuple[str, str]] = set()
    per_target: dict[str, set[tuple[str, str]]] = {}
    for target in SHIPPED_TARGETS:
        graph = {entry for entry in target_graph(cargo, target) if entry[0] not in WORKSPACE_CRATES}
        per_target[target] = graph
        shipped |= graph
    registry = {
        key
        for key in packages
        if key[0] not in WORKSPACE_CRATES
        and str(packages[key].get("source", "")).startswith("registry+")
    }
    target_only = registry - shipped

    parts: list[str] = []
    parts.append(
        "Generated by `tools/gen_third_party.py` from `Cargo.lock` and `cargo tree`; do not edit "
        "these rows by hand."
    )
    parts.append("")
    parts.append(
        "### Built for the shipped platforms (Windows x86-64 and macOS arm64)"
    )
    parts.append("")
    parts.append(
        f"{len(shipped)} registry components are in the dependency graph for at least one shipped "
        f"target. Checksums are the `Cargo.lock` registry checksums; licence strings are the "
        "declared SPDX expressions."
    )
    parts.append("")
    parts.extend(
        render_rows(
            packages,
            licences,
            shipped,
            "shipped target",
        )
    )
    parts.append("")
    parts.append("### In the lockfile but built for no shipped target")
    parts.append("")
    if target_only:
        parts.append(
            f"{len(target_only)} components are reachable only for targets the product never "
            "ships (wasm32, UEFI, other Unices). They are recorded for honesty; the Windows and "
            "macOS binaries never compile or link them, and `deny.toml`'s `[graph] targets` limits "
            "the machine check to the shipped targets."
        )
        parts.append("")
        rows = render_rows(packages, licences, target_only, "not a shipped target")
        parts.extend(rows)
    else:
        parts.append("None: every locked registry component is built for a shipped target.")
    parts.append("")
    return "\n".join(parts)


def write_block(generated: str) -> None:
    text = THIRD_PARTY.read_text(encoding="utf-8")
    start = text.find(BEGIN)
    end = text.find(END)
    if start == -1 or end == -1 or end < start:
        raise RuntimeError(f"{THIRD_PARTY} has no {BEGIN} … {END} block")
    updated = text[: start + len(BEGIN)] + "\n\n" + generated + "\n" + text[end:]
    THIRD_PARTY.write_text(updated, encoding="utf-8")
    print(f"updated {THIRD_PARTY}")


def check_block(generated: str) -> int:
    """Compare the checked-in generated block with a fresh generation (CI drift gate)."""
    text = THIRD_PARTY.read_text(encoding="utf-8")
    start = text.find(BEGIN)
    end = text.find(END)
    if start == -1 or end == -1 or end < start:
        print(f"THIRD-PARTY CHECK FAILED: {THIRD_PARTY} has no generated block", file=sys.stderr)
        return 1
    committed = text[start + len(BEGIN) : end].strip("\n")
    if committed != generated.strip("\n"):
        print(
            "THIRD-PARTY CHECK FAILED: the generated tables are stale; run "
            "`python tools/gen_third_party.py --write` and review the diff",
            file=sys.stderr,
        )
        return 1
    print(f"THIRD-PARTY CHECK PASSED: {THIRD_PARTY.name} tables match Cargo.lock + cargo tree.")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate THIRD_PARTY.md tables.")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--write", action="store_true", help="rewrite the marked block in place")
    group.add_argument(
        "--check",
        action="store_true",
        help="compare the marked block with a fresh generation (CI drift gate)",
    )
    parser.add_argument("--cargo", default=None, help="path to cargo (default: $CARGO or PATH)")
    args = parser.parse_args(argv)

    cargo = find_cargo(args.cargo)
    if cargo is None:
        print(
            "THIRD-PARTY GENERATION NOT RUN: cargo not found. Pass --cargo <path> or put cargo "
            "on PATH.",
            file=sys.stderr,
        )
        return 2
    try:
        generated = generate(cargo)
    except (OSError, RuntimeError, tomllib.TOMLDecodeError) as error:
        print(f"THIRD-PARTY GENERATION FAILED: {error}", file=sys.stderr)
        return 1
    if args.write:
        write_block(generated)
        return 0
    if args.check:
        return check_block(generated)
    print(generated)
    return 0


if __name__ == "__main__":
    sys.exit(main())
