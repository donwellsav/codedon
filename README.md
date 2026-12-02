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

**Step 7 of 10 complete — `codedon-document` + CodeMirror 6 (2026-12-02). The editor is real:**
`crates/document` (package `codedon-document`) owns position mapping (UTF‑16 ↔ bytes ↔ line/col), the
mixed-EOL run map, encoding/BOM detection and the write-back rules (lossy/legacy read-only, unmappable
refusal, re-decode verification), the save/conflict decision and structured three-way merge regions.
Contract **schema revision 4** adds six `/v1/documents/*` routes (open/save/merge/close/convert/window)
with a raw-body save, `DocumentMeta`/merge-region types and three error codes; revision‑3 file routes
are unchanged. Inside the tab panel the labelled preview is replaced by a **CodeMirror 6** editor
(exact pins from the research): 7 statically imported languages plus lazy grammar packs, theme from the
token set, dirty/external-change/conflict state machine, merge panel, T3 streamed read-only viewer,
Ctrl/Cmd+S, `announce`/labelled textbox/bidi, and a CSP style nonce. The `document_save` command crosses
Tauri IPC as a **raw body**, not JSON.

- **The measurable gate, on this Windows host, production Vite build, headless Chromium 1255:** a
  50,000-line document renders **36 DOM lines** (virtualised), editor mount→paint **182 ms**,
  keystroke→paint **p95 8.6 ms** (budget 16, in-app rAF probe — the Event Timing API cannot resolve
  16 ms), scroll **156 fps**, zero long tasks over 100 ms during the burst. The initial route is
  **~161 KiB gzip**; CodeMirror is a separate **94 KiB gzip** chunk with 118 lazy grammar chunks.
- **Rust/watch:** `cargo test --workspace --locked` green (document crate: 54 unit + 7 property tests +
  2 shared fixtures; engine: **12 real-binary document-route tests** for save/conflict/merge/encoding/
  window/tier), `cargo deny`, DAG gate (6 crates, `codedon-document → codedon-model` only),
  THIRD_PARTY regenerated. Shell crate: 67 + 14 tests; capabilities/allowlist/registry agree for the 25
  commands.
- **Web:** **89 Vitest** node tests + **18 Vitest browser-mode** tests (real Chromium **and** WebKit) +
  **13 Playwright** journeys on Chromium (open/edit/save, conflict Matrix, real CDP IME composition,
  aria snapshots, axe zero, 50k performance) and **11 + 2 skipped** on the WebKit proxy (IME and
  performance are explicitly not WKWebView evidence).
- Evidence: [`docs/scaffold-step7-evidence.md`](docs/scaffold-step7-evidence.md) — the document model,
  the save/conflict matrix, contract revision 4, the CM6 extension stack, measured numbers, deviations
  and limits, and the step-8 hand-off. Step 6's record stands at
  [`docs/scaffold-step6-evidence.md`](docs/scaffold-step6-evidence.md).
- **Known open items (named in the evidence, §8/§9):** packaged-build numbers (300 ms/1.5 s/heap) need
  the step-12 build; macOS IME/VoiceOver/NVDA remain recorded-manual; no LSP completion/diagnostics
  until step 8; mixed-EOL edits are count-based (documented); the T3 viewer serves UTF‑8 windows only.
- **Next: step 8 — `codedon-index` + `codedon-lsp`** (position mapping consumes `codedon-document`; the
  `lsp.diagnostics` event type and the fake LSP now have a producer, so the contract moves to
  revision 5).

### Step 6 delivered (still current)

- **`apps/codedon` is a Tauri 2.13.0 window** (React 19.3.1 + React Aria 1.22.1, Vite 8, TypeScript
  6.0.3) whose only OS-facing layer is `src-tauri`. It starts/attaches `codedond`, holds the bearer
  token in Rust (never in JS), shows the real connection state
  (`connecting | ready | restarting | failed` with a 1-2-4-8-16-30 s backoff, a 5/60 s failure budget
  and idle-gated restarts), renders the engine's workspaces and file tree, and its generated TypeScript
  bindings come from `codedon-api` (ts-rs 12) with a drift gate.
- **The step-6 gate is met on this Windows host:** a real launch smoke (real window, real WebView2,
  real `codedond`) reached `ready` with **zero CSP violations** in **1.57 s** process start → report;
  `docs/evidence/step6/app-window.png` is the running app.
- **Security model wired, not documented:** `tauri_build::AppManifest::commands` generates the
  permission pairs for the command allowlist, `capabilities/main.json` grants exactly those plus two
  core event permissions, there is no `@tauri-apps/plugin-*` package and no `fs`/`shell`/`http`/`log`
  plugin, the release CSP is strict (no `data:`/`blob:`/`unsafe-*` in `script-src`), and the token is
  absent from every status payload and generated binding (tests assert both).
- **Known step-6 open items:** the macOS half of the matrix is configured in CI but was not run here (no
  macOS hardware; WebKit Playwright is a proxy, not WKWebView — the WDIO real-app layer is deferred
  with step 12); `pnpm tauri dev` HMR latency was not measured; the shell's Rust crates are audited by
  `cargo deny` but are not yet in `THIRD_PARTY.md` (the generator covers the root workspace only).

### Step 5 delivered (still current)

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

