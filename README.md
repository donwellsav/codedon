# codedon (rebuild)

A fresh foundation for codedon: an agentic coding IDE for **Windows and macOS**.

This repository is intentionally new. The previous implementation lives untouched in
`../scraplibrary` as the reference, the library, and the fallback; nothing here is copied
from it yet.

## Non-negotiables

- **Best for the product, not fastest to ship.** Foundations are chosen on product fit;
  schedule is a consequence.
- **Permissive licences only**: MIT, Apache-2.0, BSD, ISC. No AGPL, GPL, or FSL in the
  shipped tree or installer. Optional components count only if proven absent from the tree.
- **Windows and macOS first-class**, including accessibility, IME, signing/notarization and
  the platform permission models.
- **Evidence over claims**: model-level tests, headless snapshots, contract tests, and
  receipts for user-visible actions.

## Status

**Step 1 complete — Rust workspace and its gates (2026-12-02).**

- Workspace root: `Cargo.toml` (`resolver = "3"`, edition 2024, package metadata, shared lints,
  release/profiling/dev profiles), `rust-toolchain.toml` pinned to Rust 1.99.0 with rustfmt and
  clippy, and a committed `Cargo.lock`.
- First dependency chain only: `codedon-model`, `codedon-api` → model, `codedon-core` → model.
  The remaining planned crates arrive with their own scaffold steps
  ([`crates/README.md`](crates/README.md)); nothing app/UI/Tauri exists yet.
- Gates wired and locally green: the licence gate (`deny.toml`, `LICENSES/`, `THIRD_PARTY.md`,
  plus a fixture crate licensed AGPL-3.0-only that must fail `cargo deny`), the DAG gate
  (`tools/check_dag.py`, self-tested against a deliberate `codedon-api → codedon-core` edge), and
  CI on `windows-2025` + `macos-14` ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)).
- Evidence: [`docs/scaffold-step1-evidence.md`](docs/scaffold-step1-evidence.md) — all local gates
  green and both fixture gates proven to bite; the CI wiring is committed but has not yet run
  because the repository has no remote (pushing was out of scope for this step).
- **Next: step 2 — `codedon-model` + `codedon-api`** (ids, path algebra, error codes, event
  envelope, `/v1` types for `health`/`workspaces`/`files`/`events`, `contract/` fixture and
  schema-diff gate).

Foundation decisions (both recorded; the two documents are reconciled with each other):

- **UI platform: decided** — [`docs/rebuild-ui-foundation.md`](docs/rebuild-ui-foundation.md)
  (Tauri 2.12 + TypeScript web UI, CodeMirror 6, xterm.js; Rust for engine/PTY/LSP-DAP/computer use;
  Rune as the documented fallback).
- **Core architecture: decided** — [`docs/rebuild-core-architecture.md`](docs/rebuild-core-architecture.md)
  (two-hop IPC, 16 Rust crates + 1 vendored, the Rust/TS seam, document/save-conflict protocol,
  terminal daemon + xterm.js, ACP-only agents, computer use, storage, platform/packaging,
  verification, reuse audit, first 10 scaffold steps, risks). Index of the numbered decisions is §13.
- **Computer use: decided** inside the core document (`C1`–`C5`, §7): permissive-only native Rust
  driver; the Orca PowerShell helper is rejected as a shippable base after an AMSI/Defender finding;
  Cua Driver is not a base while its repository ships AGPL-3.0/FSL code.
- Summary of both: [`docs/DECISIONS.md`](docs/DECISIONS.md).

Application code starts with the ten scaffold steps in §14 of the core document; each has a gate
that must be proven (on Windows **and** macOS) before the next step.

## Layout

```
crates/         Rust workspace — 3 of the 16 planned crates exist (step 1); see crates/README.md
tools/          gates: cargo-metadata DAG checker, licence-gate fixture
.github/        CI: fmt, clippy -D warnings, tests, cargo deny, licence gate, DAG gate
docs/           decisions, research, scaffold evidence
vendor/         vendored crates (MIT, attributed) — step 9
apps/codedon/   Tauri app: src/ (TS web UI) + src-tauri/ (the only OS-facing Rust) — step 6
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the
terminal daemon. Components may be reused as dependencies or ported only after a licence
audit and an explicit decision record; this repo does not fork that history.
