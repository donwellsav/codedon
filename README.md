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

**The rebuild is feature-complete against its plan: scaffold steps 1–10 are complete and the parity
phases B1–B8 are complete (2026-12-03).** The app is the Tauri shell + web UI over the Rust engine
daemon: editor (CodeMirror 6), terminal (vendored durable `terminald` + xterm.js), agents/ACP with
review and history, SCM, jobs/workflows/checks, the sandboxed staged workspace, tools/tasks/recipes,
Library/Record/Receipts, Projects/Clones/Scrapbooks, Settings/keymap/palette/quick open, Debug (DAP),
LSP depth + Problems, and packaging/release plumbing.

**The 35-capture parity gate is green as an artefact gate.** Every old `scraplibrary/docs/img/
ide-*.png` capture is mapped to a committed new capture, an aria snapshot and an asserting spec
(Chromium **and** WebKit), and `tools/parity.ps1` fails unless **35/35** exist and are non-blank:
see [`docs/parity/REPORT.md`](docs/parity/REPORT.md) and [`docs/PARITY.md`](docs/PARITY.md). CI runs
the harness on Windows **and** macOS and uploads the artefacts.

**The MCP surface is current: 62 tools / 7 resources / 7 templates** (`codedon-mcp/6`,
digest-pinned). It includes the full eleven-verb terminal-control group over the engine's
`/v1/terminal/*` proxy — `create`/`split` take **`argv` only** and are gated on a trusted workspace,
`focus` reports intent without claiming it was applied, and `transcript` returns the written file's
metadata, path and SHA-256. It also includes the ten `computer_*` tools over the native
computer-use driver (Windows UI Automation and macOS Accessibility/ScreenCaptureKit behind TCC;
schema revision 22): read-only observation, semantic actions, and tier-T2 text/keys behind explicit
per-call consent — see
[`docs/computer-use-app.md`](docs/computer-use-app.md) and, for the macOS permissions/signing/CI
limits, [`docs/computer-use-macos.md`](docs/computer-use-macos.md). Tool table:
[`docs/mcp-server.md`](docs/mcp-server.md); phase record:
[`docs/gaps-mcp-terminal.md`](docs/gaps-mcp-terminal.md).

**Honest limits (the release is not done):**

- **Installer unsigned.** B7 builds and proves the NSIS per-user installer, the MSI and the
  install/uninstall/delete-data/upgrade flows on Windows, but there are no signing or notarization
  credentials here: no signed artifact, signed feed or notarized DMG exists.
- **No macOS run.** The CI matrix includes `macos-14` for the Rust/UI/parity gates, but no macOS
  hardware was available: the app was not launched on macOS, and no universal DMG was produced or
  installed.
- **Real-webview and screen-reader automation is `[NOT RUN]`.** The captures are the production
  bundle in Chromium/WebKit (WebView2/WKWebView **proxies**), not the real webview. The exact
  blockers (no `tauri-driver`/`msedgedriver`/WDIO here; a non-release-overlay shell build currently
  exits on the updater plugin config, a B7 defect found while attempting it; no NVDA here and
  VoiceOver needs macOS) and the required runners are recorded in
  [`docs/parity/WEBVIEW-A11Y.md`](docs/parity/WEBVIEW-A11Y.md).
- **Named functional gaps remain** — recorded, not cut: the `ide-home` starter cards /
  intent→project flow, the B3 apply budget, and the per-phase no-cut ledgers.
  [`docs/PARITY-GAPS.md`](docs/PARITY-GAPS.md) is the written diff.

The rest of this README is the historical phase log (newest first), kept as the build's evidence
trail; where a later phase superseded an earlier paragraph, the final status above and the linked
evidence documents are authoritative.

## Historical phase log

**Phase B7 landed the shipped-app story** (evidence: [`docs/scaffold-phase-b7-evidence.md`](docs/scaffold-phase-b7-evidence.md)):
the Tauri bundle was fixed (a `default-run`, five `externalBin` sidecars and a per-target-triple
staging script), all mutable state moved to Tauri's identifier-named local data directory
(`%LOCALAPPDATA%\dev.codedon.desktop` / `~/Library/Application Support/dev.codedon.desktop`) with a
one-time lossless migration from the old `%LOCALAPPDATA%\codedon`, every shipped executable except
the shell staged into a content-addressed `runtime/<sha8>/` directory (the MCP server at a stable
`bin/` path because third-party agent configs reference it), the NSIS per-user installer + per-machine
MSI + universal macOS DMG bundle configuration, the `tauri-plugin-updater` 2.14.1 state machine with
minisign **and** platform-signature verification (WinVerifyTrust / SecStaticCodeCheckValidity + Team
ID + stapler), staged rollout/static feed with no downgrades, an out-of-process `codedon-crashmon`
minidump monitor whose records never leave the machine, and a hand-written release pipeline
(`windows-2025`, `macos-15`, `macos-26-intel`) that refuses to publish an unsigned stable release.
The build is proven on Windows: NSIS installer + MSI built, five sidecars shipped, silent
install/uninstall/delete-data and upgrade proofs, a real-crash record gate, and the exact unsigned
artifacts with sizes and hashes in the evidence document. What is **not** done: no signing
credentials exist here, so no signed/notarized artifact has been produced; no macOS command has been
run on this host; the real end-to-end update test needs a signed feed.

**Phase B1 landed** the library as a *consumer*, not a layer: `crates/library` (`codedon-library`)
reads the old product's generated data in place — no import, no migration — behind **contract
revision 8** (18 `/v1/library` routes, 89 route templates, 237 goldens). It validates the 322-entry
catalog and its 4,518 payload files by allow-list (the 136 GiB checkout is never walked), computes
a catalog digest over exactly what it reads, ports the old substring+IDF ranker and facets exactly,
serves records/evidence/context packs/bundles/formats/claims/attribution, and gates `copy` and
`licence-bundle` on recorded licence evidence (`NOASSERTION` refused with its note). The Library and
Record UI surfaces are wired through the Tauri allowlist; the MCP server now declares **32 tools /
7 resources / 7 templates**, including the 11 `library_*` tools. The report is generated from one
typed model into an embedded-Typst PDF (23 pages, 1,382,036 B), self-contained HTML and Markdown;
two fresh processes produce byte-identical artifacts. Gates: **G1** 322/204/115/3, 4,518 hashes and
638 licence-evidence files re-hashed with 0 problems, 316/6 licences; **G2** 1,575 ranked rows and
322 record projections equal the old engine's own ranker; **G3** open 197 ms, search 1.18 ms,
verify 44.9 s cold; **G4/G5/G6** coverage, 18/18 library Playwright tests in both browser engines
with zero axe violations, and the digest-pinned MCP surface. Evidence:
[`docs/scaffold-phase-b1-evidence.md`](docs/scaffold-phase-b1-evidence.md). Remaining B1b-owned work
(scaffold/vend jobs, format proxies, repo tools, full-text index) is in its no-cut ledger §9.

**Phase B2 landed** the receipts lifecycle on top of `codedon-receipt`: **receipt/2** with areceipt/1 reader, a self-contained derivation (the stored verdict is never an input; the whole
verdict is compared, with both digests), per-kind independence floors and the old product's
actionable `not_run`/`unverified` rows, the **three-fact verification model** (recorded seal ·
re-derived verdict · re-checked world; `verified` only with a current re-check), DSSE + in-toto
Statement v1 + minisign + SVR (no VSA), dispatch/collect (T2 argv, T1 imported CI, T3 terminal and
computer-use imports), git-notes attachment on `refs/notes/receipts`, a local TOFU key store, and
**contract revision 9** (18 `/v1/receipts` routes; 101 route templates, 267 goldens, 108 error
codes). The Receipts activity ships the list/detail/fail surfaces with a Not-verified panel, the
export dialog and the verify/re-check/collect/attach/sign actions; three new Playwright captures
run in Chromium and WebKit with zero axe violations. Evidence:
[`docs/scaffold-phase-b2-evidence.md`](docs/scaffold-phase-b2-evidence.md); its no-cut ledger names
the OS-keychain store and the receipt-view TS bindings as follow-ups (the computer-use driver
landed separately in schema revision 22: `docs/computer-use-app.md`).

**Phase B3's engine core landed** the surfaces the old product's Jobs/Workflows/Changes depended on,
without claiming a limit it did not measure. `crates/jobs` (`codedon-jobs`) ships the durable job
state machine (five phases + a persisted `cancel_requested` flag + `interrupted` by recovery only,
Tier-0 transitions), the argv-only runner (`tokio::process` + `win32job`/`rustix` tree guard, leader
exit settles, 500 KB logs with a truncation marker and bounded tails, redacted argv, FIFO admission
with checks ahead of background work), the `workflow/2` JSON DAG (validated `needs`, ancestor-only
templates, six executors, durable gates with a TTL and deny reason, safe-only resume,
`workflow-receipt/1`) and the cargo check runner (rustc JSON + libtest parsers, caps, 30 s cache,
`check-result/1`). `codedon-core` ships the staged workspace (git worktree + dirty overlay, bounded
ignore-aware copy fallback, `stage.json` truth, `FileDiff` diffs, validate-all-then-write-all apply
with root SHA-256 preconditions, backups and rollback, discard that never touches the root, six
measured probe rows with the tier derived from them), plus `codedon-core::confine` as the one
path/secret/cap resolver. Migration `0002` adds the durable-job columns and the check/workflow/gate/
stage tables, and **contract revision 10** adds 24 routes, 46 golden types, six events and 33 error
codes (125 route templates, 313 goldens, 141 error codes). **B3 is complete**: the engine mounts all
24 B3 routes (`AppState` services, the Tier-0 job consumer, startup `interrupted` recovery, audit
rows, the six B3 SSE events, the workflow/check drivers and the gate decisions), `/v1/health` carries
the live runner counters, the 46 new wire types are generated into TypeScript and drift-gated, and
the Jobs, Problems, Workflows and Changes panels (React Aria, Playwright aria/axe/keyboard captures)
sit on those routes. The measured stage copy was 4.45 s → **0.68 s**; apply was 27.1 s → **6.9 s**
(the 2 s budget is still missed: per-file durable atomic writes dominate on NTFS — the honest miss
and its fix plan are recorded). Evidence:
[`docs/scaffold-phase-b3-evidence.md`](docs/scaffold-phase-b3-evidence.md); its §8 no-cut ledger
lists the remaining items (reflink, 200-row retention/orphan reaping, the apply budget and the two
route executors that need another phase's store) — nothing is silently cut.

Step 10's hand-off has landed: the engine mounts the agent, receipt, MCP and terminal routes
(**contract revision 7**, 71 route templates, 182 goldens), the agent panel (session rail,
transcript/tool cards/plan, permission cards, queue strip, receipts, MCP status and the sandbox
honesty banner) is wired through the Tauri allowlist, and the MCP server now declares
**21 tools** (17 + the four `terminal_*` tools) over its dual-era transports. The evidence is
[`docs/scaffold-step10-evidence.md`](docs/scaffold-step10-evidence.md); step 9's durable terminal
record is [`docs/scaffold-step9-evidence.md`](docs/scaffold-step9-evidence.md).

**Step 8 of 10 complete (historical status, superseded by step 9/10 above): `codedon-index` + `codedon-lsp`; DAP split to step 8b (2026-12-02). The engine can search and talk to language servers for real:**

`crates/index` (package `codedon-index`) is the engine-side code index: the **step-5 walker** (one
walker, one ignore dialect), a contentless FTS5 `code.db` (three tables: source text with
`unicode61`, symbol names with identifiers preserved via `tokenchars '_$'`, and a trigram path
index), tree-sitter 0.27.2 with an 18-crate grammar pack and **nine first-party tag queries**
(including the corrected TypeScript query, since the grammar's own `tags.scm` yields 0 definitions),
`bm25` ranking with per-surface boosts, two-phase snippets from a bounded re-read, digest-first
incremental updates and rebuild-not-migrate lifecycle. `crates/lsp` (package `codedon-lsp`) is the
language-server client: **first-party `Content-Length` JSON-RPC framing** (`async-lsp` was rejected —
it cannot cancel an outbound request and pins `lsp-types 0.95`), 9-server registry with per-OS
detection (PATH/PATHEXT/known dirs/npm `.cmd` shims, 3 s probe, 60 s cache), a bounded pool with
Job-Object/process-group tree-kill, `lsp-types 0.97` payloads, explicit request ids with
`$/cancelRequest`, deadline/timeout and 32 MiB frame cap, UTF-16 ↔ UTF-8 translation, diagnostics on
the SSE ring, and the **preview/apply edit-safety protocol** (`base_sha256`, stale sweep abort,
outside-root/VCS/secret refusal, atomic write + rollback). A real `codedon-fake-lsp` binary speaks
the real wire for the test matrix. Contract **schema revision 5** adds 13 routes, 34 types, 7 event
types and 11 error codes (117 goldens).

- **Measured on this Windows host** (`codedon-index --example perf`, 20,000 synthetic files /
  58.5 MiB, release): build 38.3 s (522 files/s), `code.db` 187 MiB; content search rank-only
  **p95 12.5 ms**, rank+snippets (20) **p95 25.7 ms**, symbol **p95 0.28 ms**, quick-open
  **p95 0.16 ms** — all inside the step-8 thresholds at this size. The evidence records honestly that
  build throughput and `code.db` size are worse than the research harness (the product path pays the
  fs boundary's secret classifier/digest per file, and the corpus is token-dense), so the 100k-file
  gate stays a nightly/step-9 item with named follow-ups.
- **Tests:** index 52 unit + 9 gate; LSP 29 unit + 11 fake-matrix (framing goldens, both encodings,
  cancellation recorded by the fake, crash, oversize/garbage kill, edit stale/outside-root);
  engine **3 real-binary route tests** (build/search/lsp/diagnostics/edit-apply/untrusted); 1 opt-in
  real-server report. Whole workspace green; clippy `-D warnings`, `cargo deny`, DAG (8 crates,
  `index→{model,core}`, `lsp→{model,core,document}`, engine the composition root), THIRD_PARTY
  regenerated (44 rows: grammars, lsp-types, which, win32job, rustix). UI: **102 Vitest** (13 new
  index/diagnostics view-model tests) and **16/16 Playwright** (Chromium + WebKit) including a new
  quick-open journey over a now-enabled Search activity.
- Evidence: [`docs/scaffold-step8-evidence.md`](docs/scaffold-step8-evidence.md) — the schema and
  ranking, the LSP surface, contract revision 5, measured numbers, ten recorded deviations/limits,
  and the step-9/8b hand-off. Step 7's record stands at
  [`docs/scaffold-step7-evidence.md`](docs/scaffold-step7-evidence.md).
- **Known open items (all in the evidence, §8/§9):** the index is built on demand and updated by
  tests, **not yet subscribed to the watcher** (step 9 wiring; the primitives are tested); the UI
  search surface is quick-open over the loaded tree — engine content/symbol search needs new shell
  commands + regenerated bindings (step 9), and diagnostics rendering waits for the editor badge;
  DAP is **step 8b** (no crate yet, by design); macOS FSEvents/process-group behaviour and the opt-in
  real-server job are CI items, not measured on this host.
- **Next (historical): parity phase B1** — the step-10 hand-off list was closed except for the items
  the evidence records as open (a live real-adapter run and macOS). B1–B8 have since landed; see the
  final status at the top. The hand-off detail: [`docs/scaffold-step10-evidence.md`](docs/scaffold-step10-evidence.md) §13.

### Step 10 complete: the agent stack, mounted (2026-12-02)

- **Engine routes mounted** — all 23 `/v1/agents/*` routes, the 6 `/v1/receipts/*` routes, `GET/POST
  `/v1/mcp` plus `/v1/mcp/verify`, and 5 `/v1/terminal/*` proxy routes (contract **revision 7**). The
  engine's agent observer persists sessions/turns/queue rows/audit records and publishes the closed
  `agent.*` SSE events; receipts are file-stored (`<data>/receipts/<id>.json`) with the derived
  verdict, in-toto/DSSE export and fail-closed signing.
- **Agent panel** — session rail + start form, transcript with closed row kinds (message/thought/
  tool/plan/child/notice/compact/status/error/unknown-count, seq dedupe, gap reset, 400-row bound),
  modal permission cards (A/Shift+A/D/Esc, focus-trapped), queue strip (edit/reorder/retry/remove/
  clear through the routes), staged-copy actions, receipts and MCP tabs, and the persistent sandbox
  banner built from the probe rows. Tauri allowlist/capabilities/commands.json updated.
- **MCP terminal tools** — `terminal_list/read/send/wait` over the engine's terminal proxy (no
  tool-side daemon bypass), digest-pinned with the other 17; the `terminal_*` refusal is gone.
- **Real-binary tests** — the engine suite spawns the real fake-ACP adapter through `harnesses.json`:
  turn + transcript + SQLite rows + SSE mirror, permission card answered (audit row with policy
  digest + nonce), queue drain, queue mutations, staged diff/apply, protocol mismatch, resume, receipt
  round trip + fail-closed signing, MCP status/dual-era verify/401, terminal honest-unavailable, and
  the sandbox honesty assertion (t2 only when the Job Object was applied). **11 tests.**
- **UI tests** — **151 Vitest** (19 new view-model + 8 panel component tests) and **4/4 agent
  Playwright tests** on Chromium, including an axe (WCAG A/AA) scan and the permission keyboard
  matrix.
- **Measured limits stated in the evidence:** the Job Object is unavailable in the test process
  (sessions degrade to t1 and record it; the probe never claims t2); network is open at every
  shipped tier; t3/t4 are `available:false` with reasons; the fake adapter is a wire double, not a
  model, and the opt-in real-adapter run is still `[NOT RUN]`; macOS was not run.

### Step 10 crate layer (historical: the crates landed before the mount)

- **`codedon-agents`** — ACP v1 via `agent-client-protocol 5.6.1` (`Client.v1` + `ByteStreams` over a
  process *we* spawn for the guard), the session machine, the prompt queue/outbox (opencode-rune's
  MIT machine re-derived: cap 50, 32k/100k chars, halt-on-failure, explicit backoff, request-id
  dedupe), the 18-cell permission matrix + remembered kind, the `fs/*` gate over
  `codedon-core::secret`, the event ring (2 000 × 64 KiB three-stage bound) + JSONL transcript, the
  adapter registry/detection, staged copies + the measured sandbox probe/tier, the T4 turn-evidence
  draft, and two fake adapters. **64 unit + 5 real-process integration tests.**
- **`codedon-receipt`** — receipt/1 model, the nine-rule derived verdict, admissibility
  undercutters, closed reason codes, in-toto Statement v1 + DSSE PAE export with the VSA guard, and
  optional minisign sign/verify. **21 + 22 (sign) tests.**
- **`codedon-mcp`** — `rmcp 3.12` server: 17 declared tools (digest-pinned), 3 static resources + 4
  templates, four deliberately undeclared groups with reasons, one implementation for stdio and
  Streamable HTTP, and a dual-era verify worker. **8 tests.**
- **Contract revision 6** — 32 routes, 52 new types (169 goldens), 32 error codes; **the routes are
  declared but not mounted**, which the evidence record calls debt, not delivery.
- **Measured limits stated in the evidence:** the Job Object was unavailable in this test process
  (sessions degrade to t1 and record it); network is open at every shipped tier; t3/t4 are
  `available:false` with reasons; `terminal_*`/`git_*` MCP tools are not declared because the engine
  cannot honour them yet; the fake adapter is hand-rolled NDJSON rather than the SDK's `Agent` role.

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
crates/         Rust workspace (14 crates + the vendored terminald): model/api/storage/core/document/
                config/index/lsp/dap/jobs/receipt/library/agents/mcp-host/terminal/engine, DAG-enforced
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

