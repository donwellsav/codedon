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

**Step 3 of 10 complete — `codedond`, the engine daemon skeleton (2026-12-02). Still no
user-facing app yet**: no UI, no editor, no terminal and no workspaces. The ten scaffold steps in
§14 of the core document come first, and each one's gate must be proven before the next starts.

- **`crates/engine` (package `codedond`)** is a real daemon now, not a stub: `codedond
  serve|status|stop|doctor`; a loopback `127.0.0.1:0` HTTP/1.1 server with the security stack in
  one documented order (trace → catch-panic → Host allow-list → constant-time bearer token →
  contract header → CSRF → body limits), so every refusal happens **before any side effect**;
  `GET /v1/health`; the new contract route `POST /v1/shutdown` (authenticated stop — there is no
  pid signalling anywhere); `engine.json` + `engine.token` (`0600`, 32 random bytes hex); a kernel
  `engine.lock` single-instance lock (a second engine exits **20**); bounded, rotated JSON logs; a
  cancel-before-drain graceful shutdown with a 3 s deadline; honest exit codes
  `0/1/3/4/5/20`; and `panic = "unwind"` + `CatchPanicLayer` so a handler panic is a 500 envelope,
  not a dead daemon.
- **Gates green locally:** fmt, clippy `-D warnings`, **229 tests** (42 engine unit + 20 real-binary
  integration + 2 config gates + the step-2 suites), `cargo deny` (no config change), the DAG gate
  extended for `codedond` (engine → api/model only), the AGPL licence fixture, a generated
  `THIRD_PARTY.md` drift check, and an MSRV `1.98.0` check.
- Evidence: [`docs/scaffold-step3-evidence.md`](docs/scaffold-step3-evidence.md) — the middleware
  order and the ordering proof, lifecycle and exit codes, the contract revision, every command
  result, the two deviations (tower-http request-body layers vs axum's fixed body type; the
  request deadline), and the step-4 starting point. **Known open items:** CI has still not been
  observed running (the repository has no remote; pushing was out of scope), and the idle-exit
  policy (research E7) is deferred to the client-tracking step.
- **Next: step 4 — `codedon-storage`** (SQLite schema, hand-rolled migrations, write-behind
  skeleton, crash-draft journal). [`docs/scaffold-step3-evidence.md`](docs/scaffold-step3-evidence.md)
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
crates/         Rust workspace — 4 of the 16 planned crates exist; model/api/engine are real,
                core is still its step-5 skeleton; see crates/README.md
contract/v1/    the /v1 wire contract: version stamp, canonical JSON goldens, schema-diff gate
tools/          gates: cargo-metadata DAG checker, licence-gate fixture, THIRD_PARTY generator
.github/        CI: fmt, clippy -D warnings, tests, cargo deny, licence gate, DAG gate, MSRV
docs/           decisions, research, scaffold evidence
vendor/         vendored crates (MIT, attributed) — step 9
apps/codedon/   Tauri app: src/ (TS web UI) + src-tauri/ (the only OS-facing Rust) — step 6
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the
terminal daemon. Components may be reused as dependencies or ported only after a licence
audit and an explicit decision record; this repo does not fork that history.
