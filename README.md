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

**Step 2 complete — `codedon-model` + `codedon-api` and the `/v1` contract (2026-12-02).**
Still **no UI, engine, editor or terminal**: the ten scaffold steps in §14 of the core document
come first, and each one's gate must be proven before the next starts.

- **`codedon-model`** is the real vocabulary now: typed ids (`ws-`, `sess-`, `rcpt_`, `job-`,
  `evt_`), a pure path algebra (`AbsolutePath` / `RootRelativePath` / `FileUri`, Windows
  drive-case/UNC/reserved-name rules, `..` refusal, symlink-aware confinement through an injected
  `PathResolver`), `Timestamp`, file/diff/workspace summary types, the event envelope and its
  typed payloads, and receipt *reference* types only. Dependencies: `serde`, `serde_json`,
  `thiserror`, `uuid` — no IO, no clock (§3.2 rule 1).
- **`codedon-api`** carries the `/v1` request/response types for `health`, `workspaces`, `files`
  and `events`, the 37-value `ErrorCode` vocabulary and the `ApiErrorBody` envelope, the 13-route
  table, and the contract-version mechanism. No HTTP framework yet (axum arrives with the
  engine, step 3).
- **`contract/v1/`** at the repository root is the version stamp + canonical JSON goldens for all
  58 public wire cases (`VERSION`, `schema.json`, `CHANGELOG.md`, `README.md`, `golden/`), with a
  schema-diff gate that fails on an unannounced breaking change: golden drift is caught by byte
  comparison, and a digest/revision/changelog mismatch is refused by the gate test.
- **Gates green locally:** fmt, clippy `-D warnings`, 163 tests, `cargo deny` (no config change
  needed), the DAG gate (self-tested: `api`→`model` only, `model`→nothing), the AGPL licence
  fixture, and an MSRV `1.98.0` check. **MSRV resolved:** declared `rust-version = "1.98"` (§3.4
  stable−1) with the build toolchain pinned at 1.99.0; a CI job checks both.
- Evidence: [`docs/scaffold-step2-evidence.md`](docs/scaffold-step2-evidence.md) — delivered
  types, path rules, error vocabulary, the contract/version policy, and every command result.
  The two known open items are the lockfile-drift CI job and CI itself never having run (the
  repository has no remote; pushing was out of scope).
- **Next: step 3 — `codedond` skeleton** (loopback bind, token file, `engine.json`, pid/lock with
  exit 20 on a second instance, Host/Origin/token middleware, `/v1/health`, graceful shutdown,
  `serve|status|stop|doctor`). [`docs/scaffold-step2-evidence.md`](docs/scaffold-step2-evidence.md)
  ends with the starting-point list.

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
crates/         Rust workspace — 3 of the 16 planned crates exist; model and api are real
                types now, core is still its step-5 skeleton; see crates/README.md
contract/v1/    the /v1 wire contract: version stamp, canonical JSON goldens, schema-diff gate
tools/          gates: cargo-metadata DAG checker, licence-gate fixture
.github/        CI: fmt, clippy -D warnings, tests, cargo deny, licence gate, DAG gate, MSRV
docs/           decisions, research, scaffold evidence
vendor/         vendored crates (MIT, attributed) — step 9
apps/codedon/   Tauri app: src/ (TS web UI) + src-tauri/ (the only OS-facing Rust) — step 6
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the
terminal daemon. Components may be reused as dependencies or ported only after a licence
audit and an explicit decision record; this repo does not fork that history.
