#!/usr/bin/env python3
"""DAG gate: enforce the downward-only crate graph of §3.2 of the core architecture.

Reads `cargo metadata --no-deps` for this workspace and checks the hard rules from
docs/rebuild-core-architecture.md §3.2:

  * `codedon-model` has no workspace dependencies (it is the vocabulary);
  * `codedon-api` depends on `codedon-model` only;
  * `codedon-core` depends on `codedon-model` only;
  * `codedon-api` may never depend on `codedon-core` (a client must not link the server);
  * no workspace member outside the rule table may exist, so a new crate cannot slip in
    without a deliberate rule added with the scaffold step that introduced it.

Usage:
    python tools/check_dag.py                 # check this workspace
    python tools/check_dag.py --self-test     # prove the checker rejects a bad edge
    python tools/check_dag.py --cargo PATH    # cargo not on PATH (Windows local runs)

Exit codes: 0 = gate passed, 1 = DAG violation, 2 = the checker could not run.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = REPO_ROOT / "Cargo.toml"

#: Allowed workspace dependencies, per crate (§3.2 rules 1 and 3). A crate that appears in
#: the workspace but not here fails the gate: its step must add it deliberately.
ALLOWED_WORKSPACE_DEPS: dict[str, frozenset[str]] = {
    "codedon-model": frozenset(),
    # Schema revision 22: the native computer-use driver. It is a leaf crate (no workspace
    # dependency), exactly like `codedon-library`; the engine is its only consumer.
    "codedon-computer": frozenset(),
    "codedon-api": frozenset({"codedon-model"}),
    "codedon-core": frozenset({"codedon-model"}),
    # Scaffold step 7 (§14): the editor seam. A pure transformation library over the vocabulary —
    # no filesystem, no wire contract, no engine. The engine calls it; nothing calls the engine.
    "codedon-document": frozenset({"codedon-model"}),
    # Scaffold step 8 (§14, research E86): the code index. It sits above the vocabulary and below
    # core's walker/fs boundary — it depends on `codedon-core` because the step-8 gate says the
    # index walker *is* the step-5 `ignore` profile (one walker, not two). It never depends on the
    # wire contract or the engine: the engine maps its errors.
    "codedon-index": frozenset({"codedon-model", "codedon-core"}),
    # Scaffold step 8 (§14, research E81/E83): the LSP client. core supplies the confined fs
    # boundary every edit-safety write crosses; document supplies the UTF-16 ↔ byte position
    # mapping. No api (the engine maps), no engine (nothing calls upward).
    "codedon-lsp": frozenset({"codedon-model", "codedon-core", "codedon-document"}),
    # Scaffold step 3 (§14): the engine daemon consumes the wire contract and the vocabulary.
    # It is the only crate that may depend on `codedon-api` besides clients (step 6/10).
    # Scaffold step 5 (§14, research E27): the engine also holds `codedon-core`; the registry is
    # persisted through core's `RegistryCommand`s, so core stays model-only.
    # Scaffold step 7: the engine also holds `codedon-document` (the document routes call it).
    # Scaffold step 8: the engine is the composition root for the index and the LSP client.
    "codedond": frozenset({
        "codedon-api",
        "codedon-model",
        "codedon-storage",
        "codedon-core",
        "codedon-document",
        "codedon-index",
        "codedon-lsp",
        "codedon-terminal",
        # Scaffold step 10 hand-off: the engine is the composition root for the agent stack, the
        # receipts store and the MCP mount.
        "codedon-agents",
        "codedon-mcp",
        "codedon-receipt",
        # Phase B1: the engine is the composition root for the library consumer.
        "codedon-library",
        # Phase B3: the engine is the composition root for the job runner, the check runner, the
        # workflow driver and the staged-workspace engine (they never depend upward on it).
        "codedon-jobs",
        # Phase B4: the engine is the composition root for the DAP client and the Debug panel's
        # routes; the client answers reverse `runInTerminal` requests through the terminal client.
        "codedon-dap",
        # Schema revision 22: the engine owns the computer-use driver instance, the safety/consent
        # re-check and the action log.
        "codedon-computer",
    # Phase B5: the engine is the composition root for the task runner (jobs), the tool
    # registry/convert/scan/recipes services and the MCP client host.
    "codedon-mcp-host",
    }),
    # Scaffold step 4 (§14): storage is a data layer over the vocabulary. It may never depend on
    # the wire contract or the engine; the engine owns it, not the other way round.
    "codedon-storage": frozenset({"codedon-model"}),
    # Scaffold step 9 (§14): the terminal client over the vendored durable daemon. It owns the
    # session record shape (identity, layout, restore, transcript, the four tool verbs) and shares
    # the vendored protocol/framing. It may not depend on the wire contract, core, storage or the
    # engine; the shell and the engine both depend on it. The vendored daemon is a *non-member*
    # path dependency, so it is not an edge this gate sees (its own lockfile and tests cover it).
    "codedon-terminal": frozenset({"codedon-model"}),
    # Scaffold step 10 (§14): the agent stack. `codedon-agents` sits above the vocabulary and
    # core's confined fs boundary (the fs/* gate reuses core's secret classifier and
    # canonicalisation); it never depends on the wire contract, storage or the engine. The engine
    # is the composition root when the routes land (the hand-off in docs/scaffold-step10-evidence.md).
    "codedon-agents": frozenset({"codedon-model", "codedon-core"}),
    # The receipt format is pure and model-only; it must stay testable without the engine or IO.
    "codedon-receipt": frozenset({"codedon-model"}),
    # The MCP server is a *thin client* of the wire contract: it never links core, the agent crate
    # or the engine (a tool that needs a capability adds a /v1 route; the binary follows).
    "codedon-mcp": frozenset({"codedon-api", "codedon-model", "codedon-receipt"}),
    # Phase B1 (PARITY.md): the library is a **consumer**, never a core dependency (§1 rule 1,
    # §3.5 W4). It depends on no workspace crate at all — not the vocabulary, not the wire
    # contract, not core. The engine is the only crate that links it (behind its `library`
    # feature), and `codedon-mcp` reaches it through `/v1/library` routes, so the library types
    # never appear in the core or the contract.
    "codedon-library": frozenset(),
    # Phase B3 (PARITY.md): durable jobs, workflow runs/gates and check runs. It sits above the
    # vocabulary and core's confinement/secret policy and below the engine. The engine is the
    # composition root that supplies the sink, storage, events and the route invoker, so this
    # crate never depends on the wire contract, storage or the engine (§3.2 rule 2).
    "codedon-jobs": frozenset({"codedon-model", "codedon-core"}),
    # Phase B4 (PARITY.md): the DAP client. It sits above the vocabulary, core and the LSP crate
    # because it *reuses* the step-8 frame half (`codedon-lsp::jsonrpc`), the argv-only process
    # guard (`codedon-lsp::transport`) and the detection helpers (`codedon-lsp::detect`) rather than
    # forking them — the step-8 record's intended sharing (E81). It never depends on the wire
    # contract; the engine maps its types and errors onto `/v1/dap/*`.
    "codedon-dap": frozenset({"codedon-model", "codedon-core", "codedon-lsp"}),
    # Phase B5 (PARITY.md): the MCP **client** host. It reuses `codedon-jobs`' argv/env/tree guard
    # (the only spawn path in the product) and the vocabulary; it never depends on the contract,
    # storage or `codedon-mcp` (the server), so both sides of the protocol stay independent.
    "codedon-mcp-host": frozenset({"codedon-model", "codedon-jobs"}),
    # Phase B6 (PARITY.md): settings/keymap are files on disk and the shell is their only writer
    # (research phase-b6-settings.md §4.1). The crate is a pure transformation library over the
    # vocabulary — parse/validate/resolve/diff/atomic-write — with IO only at the file boundary, so
    # it sits directly above `codedon-model`. The engine does not depend on it in B6: settings are
    # shell-owned; the reader seam is recorded, not wired (§10.3).
    "codedon-config": frozenset({"codedon-model"}),
    # Phase B7 (PARITY.md): platform code-signature verification for updater artifacts. A leaf
    # crate: it depends on no workspace crate, and the shell (its only consumer) is the OS layer
    # that asks it to verify a downloaded artifact. `unsafe` is confined to its platform modules.
    "codedon-osverify": frozenset(),
}

#: Edges that are called out by name so the failure explains the decision, not just the rule.
FORBIDDEN_EDGES: dict[tuple[str, str], str] = {
    ("codedon-api", "codedon-core"): (
        "a client must not link the server (3.2 rule 3); API types the UI needs belong in "
        "codedon-api, not codedon-core"
    ),
    ("codedon-core", "codedon-api"): (
        "dependencies point down only (3.2): core is below api and must not depend upward"
    ),
    ("codedon-model", "codedon-api"): (
        "codedon-model is the vocabulary (3.2 rule 1) and may not depend on any workspace "
        "crate; api types that wrap model types must not leak back into the model"
    ),
    ("codedon-model", "codedon-core"): (
        "codedon-model is the vocabulary (3.2 rule 1) and may not depend on any workspace "
        "crate; core consumes model types, never the other way round"
    ),
    ("codedon-api", "codedond"): (
        "a client must not link the server (3.2 rule 3): codedon-api is the wire contract and "
        "must stay dependency-light for the generated bindings; codedond consumes it, never "
        "the other way round"
    ),
    ("codedon-core", "codedond"): (
        "dependencies point down only (3.2): codedond depends on core in step 5, not the reverse"
    ),
    ("codedon-storage", "codedon-api"): (
        "codedon-storage is a data layer over the vocabulary (3.2); the wire contract never "
        "reaches the database layer, and api must not depend on storage either"
    ),
    ("codedon-storage", "codedond"): (
        "dependencies point down only (3.2): the engine owns storage, never the reverse"
    ),
    ("codedon-api", "codedon-storage"): (
        "the wire contract must stay dependency-light for the generated bindings (3.2 rule 3); "
        "storage reaches up to the api crate only in a later step's explicit rule, never now"
    ),
    ("codedon-document", "codedon-core"): (
        "the document crate is a pure transformation library (step-7 research §3.1): it must be "
        "testable without a filesystem, so it may never depend on core's confined fs"
    ),
    ("codedon-document", "codedon-api"): (
        "the document crate defines its own types and the engine maps them onto the wire; a "
        "library must not depend on the contract (3.2 rule 2)"
    ),
    ("codedon-document", "codedond"): (
        "dependencies point down only (3.2): the engine calls the document crate, never the reverse"
    ),
    ("codedon-core", "codedon-document"): (
        "core sits below the document crate (3.2): the engine maps core's file stamp to the "
        "document crate's, not the other way round"
    ),
    ("codedon-api", "codedon-index"): (
        "the wire contract must stay dependency-light for the generated bindings (3.2 rule 3); "
        "the index is a feature crate and the engine maps its types onto the wire"
    ),
    ("codedon-api", "codedon-lsp"): (
        "the wire contract must stay dependency-light (3.2 rule 3); the engine maps LSP types"
    ),
    ("codedon-index", "codedon-api"): (
        "a feature crate must not depend on the wire contract (3.2 rule 2): the engine maps "
        "IndexError to ErrorCode, exactly as it does for core"
    ),
    ("codedon-index", "codedond"): (
        "dependencies point down only (3.2): the engine owns the index, never the reverse"
    ),
    ("codedon-lsp", "codedon-api"): (
        "a feature crate must not depend on the wire contract (3.2 rule 2): the engine maps "
        "LspError to ErrorCode"
    ),
    ("codedon-lsp", "codedond"): (
        "dependencies point down only (3.2): the engine owns the LSP pool, never the reverse"
    ),
    ("codedon-core", "codedon-index"): (
        "core sits below the feature crates (3.2): the index consumes core's walker, not the "
        "other way round"
    ),
    ("codedon-core", "codedon-lsp"): (
        "core sits below the feature crates (3.2): the LSP client consumes core's fs boundary"
    ),
    ("codedon-document", "codedon-lsp"): (
        "the document crate is a pure transformation library (step-7 research §3.1) and sits below "
        "the LSP client; the client calls it, never the reverse"
    ),    ("codedon-api", "codedon-document"): (
        "the wire contract must stay dependency-light (3.2 rule 3); the editor types live in "
        "codedon-api and the engine maps them, so api must not depend on the document crate"
    ),
}


@dataclass(frozen=True)
class Violation:
    crate: str
    dependency: str
    message: str

    def render(self) -> str:
        if self.dependency:
            return f"{self.crate} -> {self.dependency}: {self.message}"
        return f"{self.crate}: {self.message}"


def _norm(path: str | os.PathLike[str]) -> str:
    """Stable comparison form for paths from cargo metadata and from fixtures."""
    return os.path.normcase(os.path.normpath(str(path)))


def workspace_edges(metadata: dict) -> dict[str, set[str]]:
    """Return {workspace crate name: set of workspace crate names it depends on}.

    Only path dependencies whose target is another workspace member count as graph edges;
    registry dependencies are out of scope for this gate (the licence gate covers them).
    All dependency kinds count (normal, build, dev): a dev-only upward edge is still a cycle.
    """
    member_ids = set(metadata.get("workspace_members") or [])
    packages = metadata.get("packages") or []

    dir_to_name: dict[str, str] = {}
    id_to_name: dict[str, str] = {}
    for package in packages:
        package_id = package.get("id", "")
        name = package.get("name", "")
        id_to_name[package_id] = name
        manifest = package.get("manifest_path")
        if manifest:
            dir_to_name[_norm(Path(manifest).parent)] = name

    edges: dict[str, set[str]] = {}
    for package in packages:
        package_id = package.get("id", "")
        if package_id not in member_ids:
            continue
        name = package.get("name", "")
        dependencies: set[str] = set()
        for dependency in package.get("dependencies") or []:
            dependency_path = dependency.get("path")
            if not dependency_path:
                continue  # registry / git dependency: not part of the workspace DAG
            target = dir_to_name.get(_norm(Path(dependency_path)))
            if target is not None:
                dependencies.add(target)
        edges[name] = dependencies
    return edges


def evaluate(metadata: dict) -> list[Violation]:
    """Apply the §3.2 rules to a cargo-metadata-shaped mapping."""
    violations: list[Violation] = []
    edges = workspace_edges(metadata)

    for crate in sorted(edges):
        dependencies = edges[crate]
        allowed = ALLOWED_WORKSPACE_DEPS.get(crate)
        if allowed is None:
            violations.append(
                Violation(
                    crate,
                    "",
                    "workspace crate is not covered by the DAG rule table in "
                    "tools/check_dag.py; add its rules in the same change that adds the crate",
                )
            )
            continue
        for dependency in sorted(dependencies):
            forbidden_reason = FORBIDDEN_EDGES.get((crate, dependency))
            if forbidden_reason is not None:
                violations.append(Violation(crate, dependency, forbidden_reason))
            elif dependency not in allowed:
                permitted = ", ".join(sorted(allowed)) if allowed else "no workspace crate"
                violations.append(
                    Violation(
                        crate,
                        dependency,
                        f"not an allowed workspace dependency (allowed: {permitted})",
                    )
                )
    return violations


# --------------------------------------------------------------------------------------------
# Self-test: synthesise cargo-metadata-shaped graphs, including the deliberate api -> core edge.
# --------------------------------------------------------------------------------------------


def synthesize(edges: dict[str, list[str]]) -> dict:
    """Build the subset of `cargo metadata --no-deps` output the gate reads."""
    base = Path("/synthetic") if os.name != "nt" else Path("C:/synthetic")
    packages = []
    for name, dependencies in edges.items():
        packages.append(
            {
                "id": f"path+file:///{name}#0.1.0",
                "name": name,
                "manifest_path": str(base / name / "Cargo.toml"),
                "dependencies": [
                    {"name": dependency, "path": str(base / dependency)}
                    for dependency in dependencies
                ],
            }
        )
    return {
        "workspace_members": [package["id"] for package in packages],
        "packages": packages,
    }


SELF_TEST_CASES: tuple[tuple[str, dict[str, list[str]], bool], ...] = (
    (
        "step-2 workspace (model <- api, model <- core) is accepted",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
        },
        False,
    ),
    (
        "step-3 workspace (model <- api, model <- core, api/model <- codedond) is accepted",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model"],
        },
        False,
    ),
    (
        "step-4 workspace (model <- storage, model/api/storage <- codedond) is accepted",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-storage": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model", "codedon-storage"],
        },
        False,
    ),
    (
        "step-5 workspace (model <- storage/core, model/api/storage/core <- codedond) is accepted",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-storage": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model", "codedon-storage", "codedon-core"],
        },
        False,
    ),
    (
        "codedon-core -> codedon-storage is rejected (the engine persists core's commands)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model", "codedon-storage"],
            "codedon-storage": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model", "codedon-storage", "codedon-core"],
        },
        True,
    ),
    (
        "codedon-storage -> codedon-api is rejected (storage is below the wire contract)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-storage": ["codedon-model", "codedon-api"],
            "codedond": ["codedon-api", "codedon-model", "codedon-storage"],
        },
        True,
    ),
    (
        "codedon-storage -> codedond is rejected (the engine owns storage, not the reverse)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-storage": ["codedon-model", "codedond"],
            "codedond": ["codedon-api", "codedon-model", "codedon-storage"],
        },
        True,
    ),
    (
        "step-8 workspace (index/lsp above core, engine the composition root) is accepted",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-document": ["codedon-model"],
            "codedon-index": ["codedon-model", "codedon-core"],
            "codedon-lsp": ["codedon-model", "codedon-core", "codedon-document"],
            "codedond": [
                "codedon-api",
                "codedon-model",
                "codedon-storage",
                "codedon-core",
                "codedon-document",
                "codedon-index",
                "codedon-lsp",
            ],
        },
        False,
    ),
    (
        "codedon-index -> codedon-api is rejected (a feature crate must not link the wire contract)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-index": ["codedon-model", "codedon-api"],
            "codedond": ["codedon-api", "codedon-model", "codedon-index"],
        },
        True,
    ),
    (
        "codedon-lsp -> codedon-api is rejected (a feature crate must not link the wire contract)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-document": ["codedon-model"],
            "codedon-lsp": ["codedon-model", "codedon-api"],
            "codedond": ["codedon-api", "codedon-model", "codedon-lsp"],
        },
        True,
    ),
    (
        "codedon-api -> codedon-lsp is rejected (the contract must not link a feature crate)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model", "codedon-lsp"],
            "codedon-core": ["codedon-model"],
            "codedon-document": ["codedon-model"],
            "codedon-lsp": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model"],
        },
        True,
    ),
    (
        "codedon-core -> codedon-index is rejected (dependencies point down only)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model", "codedon-index"],
            "codedon-index": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model", "codedon-index"],
        },
        True,
    ),
    (
        "codedon-api -> codedond is rejected (a client must not link the server)",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model", "codedond"],
            "codedon-core": ["codedon-model"],
            "codedond": ["codedon-api", "codedon-model"],
        },
        True,
    ),
    (
        "deliberate codedon-api -> codedon-core edge is rejected",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model", "codedon-core"],
            "codedon-core": ["codedon-model"],
        },
        True,
    ),
    (
        "upward codedon-core -> codedon-api edge is rejected",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model", "codedon-api"],
        },
        True,
    ),
    (
        "codedon-model depending on codedon-api is rejected",
        {
            "codedon-model": ["codedon-api"],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
        },
        True,
    ),
    (
        "codedon-model depending on codedon-core is rejected",
        {
            "codedon-model": ["codedon-core"],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
        },
        True,
    ),
    (
        "a crate missing from the rule table is rejected",
        {
            "codedon-model": [],
            "codedon-api": ["codedon-model"],
            "codedon-core": ["codedon-model"],
            "codedon-surprise": ["codedon-model"],
        },
        True,
    ),
)


def self_test() -> int:
    failures = 0
    for description, edges, expect_rejection in SELF_TEST_CASES:
        violations = evaluate(synthesize(edges))
        rejected = bool(violations)
        if rejected != expect_rejection:
            failures += 1
            print(f"  FAIL  {description}: rejected={rejected}, expected {expect_rejection}")
            continue
        if expect_rejection:
            rendered = "; ".join(violation.render() for violation in violations)
            print(f"  ok    {description} -> {rendered}")
        else:
            print(f"  ok    {description}")

    # The api -> core case must reject *that* edge, not just fail for some other reason.
    api_core_violations = evaluate(
        synthesize(
            {
                "codedon-model": [],
                "codedon-api": ["codedon-model", "codedon-core"],
                "codedon-core": ["codedon-model"],
            }
        )
    )
    if not any(
        violation.crate == "codedon-api" and violation.dependency == "codedon-core"
        for violation in api_core_violations
    ):
        failures += 1
        print("  FAIL  api -> core rejection does not name the codedon-api/codedon-core edge")

    # So must a model -> api edge: the vocabulary crate may not depend on anything.
    model_api_violations = evaluate(
        synthesize(
            {
                "codedon-model": ["codedon-api"],
                "codedon-api": ["codedon-model"],
                "codedon-core": ["codedon-model"],
            }
        )
    )
    if not any(
        violation.crate == "codedon-model" and violation.dependency == "codedon-api"
        for violation in model_api_violations
    ):
        failures += 1
        print("  FAIL  model -> api rejection does not name the codedon-model/codedon-api edge")

    if failures:
        print(f"\nDAG SELF-TEST FAILED: {failures} self-test(s) failed.", file=sys.stderr)
        return 1
    print(f"\nDAG SELF-TEST PASSED: {len(SELF_TEST_CASES) + 2} checks.")
    return 0


# --------------------------------------------------------------------------------------------
# Real gate: cargo metadata --no-deps
# --------------------------------------------------------------------------------------------


def find_cargo(explicit: str | None) -> str | None:
    if explicit:
        return explicit
    env_cargo = os.environ.get("CARGO")
    if env_cargo and Path(env_cargo).is_file():
        return env_cargo
    found = shutil.which("cargo")
    if found:
        return found
    return None


def load_metadata(cargo: str, manifest: Path) -> dict:
    command = [
        cargo,
        "metadata",
        "--no-deps",
        "--format-version",
        "1",
        "--manifest-path",
        str(manifest),
    ]
    completed = subprocess.run(
        command,
        cwd=str(manifest.parent),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if completed.returncode != 0:
        raise RuntimeError(
            f"`{' '.join(command)}` failed with exit code {completed.returncode}:\n"
            f"{completed.stderr.strip()}"
        )
    try:
        return json.loads(completed.stdout)
    except json.JSONDecodeError as error:  # pragma: no cover - defensive
        raise RuntimeError(f"cargo metadata did not return JSON: {error}") from error


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Enforce the codedon crate DAG (§3.2).")
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="synthesise graphs (including api -> core) and assert the checker rejects bad edges",
    )
    parser.add_argument("--cargo", default=None, help="path to cargo (default: $CARGO or PATH)")
    parser.add_argument(
        "--manifest-path",
        default=str(DEFAULT_MANIFEST),
        help="workspace manifest (default: repository Cargo.toml)",
    )
    parser.add_argument(
        "--metadata-file",
        default=None,
        help="read a saved cargo metadata JSON file instead of running cargo",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    try:
        if args.metadata_file:
            with open(args.metadata_file, encoding="utf-8") as handle:
                metadata = json.load(handle)
        else:
            cargo = find_cargo(args.cargo)
            if cargo is None:
                print(
                    "DAG GATE NOT RUN: cargo not found. Pass --cargo <path> or put cargo on PATH\n"
                    "(e.g. --cargo C:\\Users\\<user>\\.rustup\\toolchains\\stable-x86_64-pc-windows-msvc\\bin\\cargo.exe).",
                    file=sys.stderr,
                )
                return 2
            metadata = load_metadata(cargo, Path(args.manifest_path))
    except (OSError, RuntimeError) as error:
        print(f"DAG GATE NOT RUN: {error}", file=sys.stderr)
        return 2

    edges = workspace_edges(metadata)
    print("workspace dependency edges:")
    for crate in sorted(edges):
        if edges[crate]:
            for dependency in sorted(edges[crate]):
                print(f"  {crate} -> {dependency}")
        else:
            print(f"  {crate} -> (none)")

    violations = evaluate(metadata)
    if violations:
        print(f"\nDAG GATE FAILED: {len(violations)} violation(s).", file=sys.stderr)
        for violation in violations:
            print(f"  - {violation.render()}", file=sys.stderr)
        return 1

    print(f"\nDAG GATE PASSED: {len(edges)} workspace crates, every edge points down (3.2).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
