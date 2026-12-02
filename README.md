# codedon (rebuild)

A fresh foundation for codedon: an agentic coding IDE for **Windows and macOS**.

This repository is intentionally new. The previous implementation lives untouched in
`../scraplibrary` as the reference, the library, and the fallback; nothing here is copied
from it yet.

## Non-negotiables

- **Best for the product, not fastest to ship.** Foundations are chosen on product fit;
  schedule is a consequence.
- **Permissive licences only**: MIT, Apache-2.0, BSD, ISC, CC0, BSL-1.0, Unlicense. No AGPL,
  GPL, or FSL in the shipped tree or installer. Optional components count only if proven absent.
- **Windows and macOS first-class**, including accessibility, IME, signing/notarization and
  the platform permission models.
- **Evidence over claims**: model-level tests, headless snapshots, contract tests, and
  receipts for user-visible actions.

## Status

**Step 5 of 10 complete — `codedon-core`: workspace registry, confined filesystem boundary,
watcher, event bus and SSE (2026-12-02). Still no user-facing app yet**: no UI, no editor, no
terminal. The ten scaffold steps in §14 of the core document come first, and each one's gate must be
proven before the next starts.

- **`crates/core` (package `codedon-core`) is now real.** It owns the workspace registry (ids, the
  `.codedon/workspace.json` marker, volume-probed root keys so Windows case variants and macOS
  NFC/NFD spellings are one workspace, junction/alias duplicate detection via `file-id`, forbidden
  roots, 64 registered / 8 open limits, trust as a separate row), the confined filesystem boundary
  (every leaf canonicalises its parent and containment-checks it; symlink/junction leaves are
  refused; VCS internals and `.codedon/` are unreadable; 1 MiB writes / 4 MiB reads with typed
  binary/UTF-8/oversize refusals; atomic same-directory writes; SHA-256 digests; a hand-rolled
  secret classifier that flags rather than blocks user saves), an `ignore`-based one-level listing
  and walk (gitignore semantics, `.codedon`/VCS filtered, `ignored` flag), one `notify` supervisor
  for all roots (200 ms debounce, rename stitching, a lazy bounded `FileIdCache` instead of the
  expensive default, rescan/overflow gaps, PollWatcher on UNC), and the event bus (a single ring of
  `Event`/`Gap` frames bounded at 4,096 entries / 32 MiB, broadcast fan-out, `EventId` cursor replay
  with typed gap classification, 8-subscriber cap, per-path dedupe).
- **`codedond` serves the 12 contract routes**: `/v1/workspaces*` (list/create/get/open/close and the
  new revision-3 trust route), `/v1/files*` (list/stat/read/write/rename) and `/v1/events*` (SSE
  replay+live outside the request timeout, and JSON replay). The registry is persisted through the
  step-4 write-behind (`RegistryCommand` → `Write`; trust is Tier-0 and audited), loaded at startup,
  and `POST /v1/shutdown` still ends an open SSE stream and exits 0. `doctor --json` reports
  workspaces and the live core counters.
- **Contract revision 3**: typed `SseGap` + closed `GapReason`, `EventsReplayResponse.gap`,
  `POST /v1/workspaces/{id}/trust`, `FileMeta.sensitive`, `FileEntry.ignored`, `CoreHealth`, and the
  comma-separated `types=` query form; 67 golden cases, re-blessed once, digest in
  `contract/v1/VERSION`.
- **Gates green locally:** fmt, clippy `-D warnings`, **422 tests** (421 passed, 1 ignored — the
  contract bless test), including **79 core unit tests + 9 security-suite tests** (traversal,
  junction escape, VCS/secret, binary/oversize, long paths, case collisions, a check-to-write link
  race) and **10 real-binary step-5 tests** (routes, SSE replay/gap, subscriber cap, timeout
  exemption, shutdown, restart persistence, doctor); `cargo deny` with `CC0-1.0`/`BSL-1.0`/
  `Unlicense` added; the DAG gate extended for `codedond → codedon-core`; the AGPL licence fixture;
  a regenerated `THIRD_PARTY.md` (158 shipped-graph components, drift-free); and MSRV `1.98.0`.
- Evidence: [`docs/scaffold-step5-evidence.md`](docs/scaffold-step5-evidence.md) — route/security
  contract, event/replay semantics, watcher behaviour, deviations, gate results and the step-6
  starting point. Step 4's record remains at
  [`docs/scaffold-step4-evidence.md`](docs/scaffold-step4-evidence.md). **Known open items:** CI has
  still not been observed running (the repository has no remote), so the macOS half of the watcher
  gate is untested on hardware; mapped network drives need `codedon-platform`; git and jobs are
  step 5b.
- **Next: step 6 — the Tauri shell + generated bindings + engine client.**
  [`docs/scaffold-step5-evidence.md`](docs/scaffold-step5-evidence.md) ends with the starting-point
  list.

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
crates/         Rust workspace — 5 of the 16 planned crates exist; model/api/storage/core/engine are
                real; see crates/README.md
contract/v1/    the /v1 wire contract: version stamp, canonical JSON goldens, schema-diff gate
tools/          gates: cargo-metadata DAG checker, licence-gate fixture, THIRD_PARTY generator
.github/        CI: fmt, clippy -D warnings, tests, step-5 gate, cargo deny, licence gate, DAG, MSRV
docs/           decisions, research, scaffold evidence
vendor/         vendored crates (MIT, attributed) — step 9
apps/codedon/   Tauri app: src/ (TS web UI) + src-tauri/ (the only OS-facing Rust) — step 6
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the terminal daemon.
Components may be reused as dependencies or ported only after a licence audit and an explicit
decision record; this repo does not fork that history.
