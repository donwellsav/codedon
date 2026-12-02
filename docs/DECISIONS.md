# Decisions

Foundation decisions are recorded here as ADR-style notes. A decision includes the
candidates considered, the weighted criteria, the evidence, the choice, and what would
falsify it.

1. **UI platform — decided 2026-12-02** in
   [`rebuild-ui-foundation.md`](rebuild-ui-foundation.md): Tauri 2.12 + TypeScript web UI,
   CodeMirror 6, xterm.js; Rust for engine, PTY, LSP/DAP transport, computer use and sandbox;
   Rune is the documented fallback on a measurement trigger.

   Consequences recorded in the core architecture (which was written in parallel and is
   reconciled with this decision): the IPC is a **two-hop** model (webview ↔ Tauri shell ↔
   engine, with the engine token only in the shell); there is **no Rust text engine** — CM6 owns
   text, highlighting, IME, bidi and a11y, and the Rust side keeps only the document/save-conflict
   protocol and position mapping; the terminal renderer is xterm.js over the existing daemon;
   platform services are Tauri plugins in `src-tauri`; the UI tests are Playwright + Vitest; and
   the Windows installer becomes per-user NSIS with an optional MSI (Tauri's updater path).

2. **Core architecture: processes, crates, editor, terminal, agents, computer use,
   storage, platform services, packaging, verification** — **decided 2026-12-02** in
   [`rebuild-core-architecture.md`](rebuild-core-architecture.md).

   The decisions are numbered `P*` (process model), `W*` (workspace/crates), `E*` (editor
   and text), `T*` (terminal), `A*` (agents), `C*` (computer use), `S*` (storage),
   `L*` (platform/packaging), `V*` (verification). Each has: chosen option, rejected
   options with the reason, and a **falsifier** — the observation that would reopen it.
   The consolidated index is §13 of that document.

   The shape in one paragraph: a thin UI app over an out-of-process engine daemon
   (`codedond`) reached over loopback HTTP/JSON + SSE; terminals in the reused
   `codedon-terminald` (Orca-derived, MIT); computer use in a signed native-Rust helper
   behind a contract with receipts; agents controlled through ACP only (terminal PTYs for
   TUIs), with the prompt queue/outbox ported from opencode-rune and receipts derived,
   never authored; SQLite + hand-rolled migrations + OS keychain; native platform services,
   per-user MSI + universal signed/notarized DMG; and a verification system (model-first
   crates, contract goldens, fake adapters, headless snapshots, real-app integration on both
   OSes, a claims ledger, a mutation budget) built to keep an agent-written codebase honest.

   **Component decision recorded 2026-12-02:** `docs/research/step-3-engine-stack.md` fixes the
   transport/lifecycle stack for steps 3–4 (axum 0.8.9 + tower-http 0.7.1 on tokio 1.54.1, fs4
   single-instance lock, rusqlite 0.43.0 bundled) and records the deviations this document adopts:
   E2 (host guard + tower-http `csrf` instead of hand-rolled Origin checks), E6 (kernel file lock
   and authenticated `POST /v1/shutdown` instead of pid records and signals), E8 (`panic =
   "unwind"` for the engine) and, found at scaffold step 3, the Q2 fallback (tower-http's
   request-body layers do not compose with an axum `Router`; the 16 MiB cap is axum's
   `DefaultBodyLimit` and the total request deadline is `TimeoutLayer`). *(updated by research E15)*

   **Component decision recorded 2026-12-02:** `docs/research/step-5-core-fs-stack.md` fixes the
   core stack and the decisions this document adopts: `ignore` 0.4.35 (walker + `IncrementalIgnore`),
   `notify` 9.0.0 with an **explicit** `macos_fsevent` feature (the architecture's "default-features
   off" was a macOS build break), `notify-debouncer-full` 0.8.0 (debounce + rename stitching) with a
   custom **lazy bounded** `FileIdCache` instead of the recommended tree-walking one (measured
   531–619 ms per 10k-file watch), one watcher supervisor, a **ring of Event|Gap frames** so a
   watcher loss is replayable, the `EventId` (UUIDv7) cursor (the step-3 text's `u64` is superseded by
   the step-2 contract), SHA-256 as the file identity (blake3 rejected: the algorithm is
   client-visible), `atomic-write-file` for writes, a first-party secret classifier with a written
   policy (user saves never blocked; the agent gate refuses), volume-probed root keys (Windows is
   case-insensitive but Unicode-**sensitive**; macOS is both insensitive), and the model-only core
   edge with the engine persisting `RegistryCommand`s. Contract revision 3 adds the gap types, the
   trust route and the two additive file flags; git/jobs are split into **step 5b**. Evidence and
   deviations: [`scaffold-step5-evidence.md`](scaffold-step5-evidence.md).

3. **Computer use** — decided inside #2 (`C1`–`C5`, §7). Permissive-only: the driver is
   native Rust (Windows UIA, macOS Accessibility + ScreenCaptureKit); the Orca PowerShell
   runtime is rejected (AMSI/Defender false positive, untyped shipped surface); Cua Driver
   is not a base while its repository ships AGPL-3.0 perception and FSL Spaces code.
   Recorded here separately because the licence gate, not the design, decides it.

## Implementation status

Both decision documents above are the governing decisions; implementation follows the ten
scaffold steps in §14 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md).

- **Scaffold step 1 — complete 2026-12-02.** Rust workspace (resolver 3, pinned 1.99.0
  toolchain, §3.4 lints), the first three crates (`codedon-model`, `codedon-api`,
  `codedon-core`), the licence gate (`deny.toml` + AGPL fixture) and the DAG gate
  (`tools/check_dag.py`, self-tested against a deliberate `codedon-api → codedon-core` edge),
  with CI on `windows-2025` + `macos-14`. Evidence, deviations and the next step:
  [`scaffold-step1-evidence.md`](scaffold-step1-evidence.md).
- **Scaffold step 2 — complete 2026-12-02.** `codedon-model` (typed ids, pure path algebra with
  Windows drive-case/UNC/reserved-name rules and symlink-aware confinement, timestamp, file,
  diff, workspace, event envelope/payloads, receipt references) and `codedon-api` (`/v1`
  request/response types for health/workspaces/files/events, the 37-value error vocabulary, the
  route table, the contract-version mechanism). `contract/v1/` adds the version stamp, canonical
  JSON goldens for all 58 public wire cases and a schema-diff gate that refuses an unannounced
  breaking change. MSRV resolved to 1.98 (declared) against the pinned 1.99.0 build toolchain,
  with a CI MSRV job; the first third-party crates are recorded in `THIRD_PARTY.md` and
  `LICENSES/`. 163 tests, clippy clean, `cargo deny` unchanged, DAG gate and licence fixture
  green. Evidence and the step-3 starting point:
  [`scaffold-step2-evidence.md`](scaffold-step2-evidence.md).
- **Scaffold step 3 — complete 2026-12-02.** `crates/engine` (package `codedond`, lib + bin) is the
  real engine skeleton: `serve`/`status`/`stop`/`doctor`, loopback `127.0.0.1:0` HTTP/1.1 with the
  security stack in the documented order (trace → catch-panic → Host allow-list → bearer token →
  contract header → CSRF → body limits), `GET /v1/health` and the new contract route
  `POST /v1/shutdown` (schema revision 2), `engine.json` + `engine.token` (`0600`, 32 random bytes
  hex), the `fs4` `engine.lock` single-instance lock (second engine exits 20), bounded rotating
  JSON logs, the cancel-before-drain 3 s graceful shutdown, exit codes 0/1/3/4/5/20, and the
  release profile switched to `panic = "unwind"` with `CatchPanicLayer`. 229 tests (42 engine unit,
  20 real-binary integration, 2 config gates + the step-1/2 suites), clippy clean, `cargo deny`
  unchanged, DAG gate extended for `codedond`, THIRD_PARTY tables generated and gated. Evidence,
  deviations (Q2, `RequestBodyDeadlineLayer`) and the step-4 starting point:
  [`scaffold-step3-evidence.md`](scaffold-step3-evidence.md).
- **Scaffold step 4 — complete 2026-12-02.** `crates/storage` (package `codedon-storage`) is the
  engine's data layer: one SQLite database per data directory with the researched pragma set
  (`journal_mode=WAL` verified, Tier-0 `synchronous=FULL`, `mmap_size=0`, `defensive`, macOS
  `fullfsync`), the hand-rolled forward-only migration runner (SHA-256 content checksums,
  refuse-newer/refuse-modified, one `BEGIN IMMEDIATE` per migration, `VACUUM INTO` snapshots), the
  initial 15-table schema, the single-writer write-behind (std writer thread + bounded
  `tokio::sync::mpsc` + `oneshot` acks, keyed coalescing, backpressure, degraded state) and the
  `CDR2` crash-draft journal (per-buffer atomic snapshot, two CRC32s, clean-shutdown marker, caps).
  `codedond` opens storage after the lock and before `engine.json` (which now carries
  `schema.db_user_version`), recovers drafts at startup, maps fatal storage refusals to exit 1 with
  stable codes, and shuts down flush → `wal_checkpoint(TRUNCATE)` → clean marker → record removal →
  lock release last; `doctor` reports SQLite/database/WAL/backups/drafts/marker. 312 tests (58
  storage unit, 15 storage integration incl. a real `TerminateProcess` draft recovery, 44 engine
  unit, 8 new real-binary storage tests + the step-1/2/3 suites), clippy clean, `cargo deny`
  unchanged, DAG gate extended for `codedon-storage`, THIRD_PARTY regenerated (132 components,
  `LICENSES/Zlib.txt` added for `foldhash`). Evidence, deviations and the step-5 starting point:
  [`scaffold-step4-evidence.md`](scaffold-step4-evidence.md).
- **Scaffold step 5 — complete 2026-12-02.** `crates/core` (package `codedon-core`) is the real
  domain layer: the workspace registry (ids, `.codedon/workspace.json` marker, volume-probed root
  keys and `file-id` duplicate detection, forbidden roots, 64/8 limits, trust as a separate row), the
  confined filesystem boundary (canonical parent containment for every leaf, symlink/junction
  refusal, VCS/`.codedon` refusal, 1 MiB write / 4 MiB read caps, binary/UTF-8/oversize refusals,
  atomic writes, SHA-256 digests, the secret classifier with the §7.4 policy), the `ignore`-based
  listing/walk, **one** `notify` supervisor (debounce, rename stitching, lazy bounded `FileIdCache`,
  rescan/overflow gaps, PollWatcher on UNC), and the event bus (a single ring of `Event`/`Gap`
  frames bounded at 4,096/32 MiB, broadcast, `EventId` replay with typed gap classification, 8
  subscribers, per-path dedupe). `codedond` mounts the 12 contract routes, persists the registry
  through the step-4 write-behind (trust Tier-0 + audited), loads registrations at startup, ends
  SSE streams on shutdown, and `doctor` reports workspaces + live core counters. Contract revision 3
  (`SseGap`/`GapReason`, replay `gap`, trust route, `FileMeta.sensitive`, `FileEntry.ignored`,
  `CoreHealth`, comma-separated `types=`) is re-blessed once (67 goldens). 422 tests (421 passed, 1
  ignored), clippy clean, `cargo deny` green with `CC0-1.0`/`BSL-1.0`/`Unlicense` added, DAG gate
  extended for `codedond → codedon-core`, THIRD_PARTY regenerated (158 components), MSRV 1.98.0.
  Evidence, deviations and the step-6 starting point:
  [`scaffold-step5-evidence.md`](scaffold-step5-evidence.md).
- **Scaffold step 6 — complete 2026-12-02.** `apps/codedon` is the Tauri 2.13.0 shell (its own
  cargo workspace under `apps/codedon/src-tauri`) plus a React 19.3.1 / React Aria Components 1.22.1
  / Vite 8.4.1 / TypeScript 6.0.3 web UI. `src-tauri` is the only OS-facing layer: it holds the
  engine token (never in JS), starts/attaches `codedond` with an explicit `--data-dir`, runs the
  four-state restart supervisor (1-2-4-8-16-30 s backoff, 5 failures/60 s → one diagnostics dialog,
  idle-gated restarts, contract mismatch fatal), builds the native role-based menu, initialises
  single-instance/window-state/dialog/notification/clipboard/deep-link/opener/autostart **from
  Rust**, and exposes a 19-command allowlist that `tauri_build::AppManifest::commands` turns into
  permissions (a strict CSP, no plugin JS, no fs/shell/http/log plugin). TypeScript types are
  generated from `codedon-api` (ts-rs 12, wire projections proven against every contract golden) and
  the command registry from `tauri::command_metadata!`, with drift gates in both languages. Measured
  here: real launch smoke → `ready` with zero CSP violations in 1.57 s; supervisor integration tests
  kill a real child and observe `ready → restarting → ready`; 76 shell tests, 63 Vitest, 14
  Playwright (Chromium+WebKit, aria snapshots + axe zero), npm licence gate, bindings check, cargo
  deny. **Recorded deviations:** Node/pnpm pinned to the installed 26.13.0/12.9.1 (research said
  26.14.0/12.25.1); five **unmodified transitive MPL-2.0 crates** from Tauri's
  `tauri-utils`/`dirs` graph (`cssparser`, `cssparser-macros`, `dtoa-short`, `selectors`,
  `option-ext`) — Tauri's build-time HTML/CSP pipeline is not removable, so they are recorded as
  per-crate `deny.toml` exceptions with reasons rather than a global allow-list entry; the shell is a
  separate cargo workspace so the root Rust gates stay Node-free. Evidence, the CSP, the command
  list and the step-7 hand-off: [`scaffold-step6-evidence.md`](scaffold-step6-evidence.md).
- **Scaffold step 7 — complete 2026-12-02.** `crates/document` (package `codedon-document`, depends on
  `codedon-model` only) owns the editor seam's rules: UTF‑16 ↔ bytes ↔ line/col positions with refusals
  instead of clamping, the mixed-EOL RLE run map (byte-identical unedited saves), encoding/BOM
  detection (`encoding_rs` + `chardetng`), lossy/legacy read-only decisions, the unmappable refusal and
  a re-decode verification before every save, the five-outcome save/conflict decision, three-way merge
  regions from `similar::merge` with a line/time budget and an honest coarse fallback, and the
  T1/T2/T3 tier caps. Contract **schema revision 4** adds six `/v1/documents/*` routes (open, raw-body
  save, merge, close, convert, streamed window), 15 types, three error codes (mappable via
  `details.kind` for conflicts, not new conflict codes) and 82 goldens; revision‑3 file routes are
  untouched. The engine adds a bounded per-buffer session registry (8 buffers/32 MiB base text) and the
  document routes; core gains complete document reads, line-aligned window reads, a capped write and a
  streaming file stamp, while the step-5 file-route caps stay exactly as they were. The Tauri shell adds
  six commands, with `document_save` crossing IPC as a **raw body** (metadata in a percent-encoded
  header) and the engine token still Rust-only. The webview replaces the labelled preview with
  CodeMirror 6 (exact pins: state 6.7.6, view 6.44.2, …), composed explicitly (no `basicSetup`), with
  three compartments for T2 degradation, 7 static languages + lazy `language-data` grammars, a theme
  derived only from step-6 tokens, dirty/external-change/conflict state, merge panel, T3 viewer,
  Ctrl/Cmd+S, `announce`/labelled textbox/bidi and a CSP style nonce. Measured on the production build
  here: 50k lines → 36 rendered lines, mount→paint 182 ms, keystroke→paint p95 8.6 ms (budget 16),
  scroll 156 fps, initial route ~161 KiB gzip, editor 94 KiB gzip + 118 lazy grammar chunks; 54+7+2
  document-crate tests, 12 real-binary document-route tests, 89 Vitest, 18 Vitest-browser
  (Chromium+WebKit), 13 Chromium Playwright journeys (real CDP IME, aria/axe, perf) and 11+2 WebKit.
  **Recorded deviations/limits:** 7 static languages instead of the research's 26 (the rest lazy);
  stable (not per-load) CSS style nonce with `script-src 'self'`; packaged-build 300 ms/1.5 s/heap
  numbers deferred to the signed build; macOS IME/screen-reader remain recorded-manual; T3 windows are
  UTF‑8 only; mixed-EOL edits adapt by terminator count. Evidence, matrix and step-8 hand-off:
  [`scaffold-step7-evidence.md`](scaffold-step7-evidence.md).
- **Scaffold step 8 — complete 2026-12-02.** `crates/index` (package `codedon-index`, depends on
  `codedon-model` + `codedon-core` so the walker *is* the step-5 `IgnoreProfile::index` walker)
  owns the code index: a contentless FTS5 `code.db` (`content(path,text)` / `names` with `tokenchars
  '_$'` / trigram `paths`), `bm25` ranking with per-surface boosts, two-phase snippets from a bounded
  re-read, tree-sitter 0.27.2 + an 18-grammar-crate pack + **nine first-party tag queries** (the
  TypeScript one fixes the grammar's published query yielding 0 definitions) + a documented
  heuristic/line-scanner fallback, digest-first incremental primitives, and rebuild-not-migrate
  lifecycle. `crates/lsp` (package `codedon-lsp`, depends on model/core/document) owns the
  language-server client: **first-party `Content-Length` JSON-RPC framing** (explicit ids,
  `$/cancelRequest`, deadlines, 32 MiB cap; `async-lsp` rejected because it cannot cancel and pins
  `lsp-types 0.95`), `lsp-types 0.97` payloads, a 9-server registry with per-OS detection (PATH/
  PATHEXT/known dirs/npm `.cmd` shim resolution, 3 s probe, 60 s cache), a bounded pool with
  Windows Job-Object / Unix process-group tree-kill and scrubbed environments, UTF-16↔UTF-8
  translation, diagnostics on the SSE ring, and the preview/apply edit-safety protocol
  (`base_sha256`, whole-sweep stale abort, outside-root/VCS/secret refusals, atomic write + rollback,
  single-use 60 s plans). A real `codedon-fake-lsp` binary is the protocol double. Contract
  **schema revision 5**: 13 routes, 34 types, 7 closed event types, 11 error codes, 117 goldens.
  Engine: `IndexService`/`LspService` per workspace, 13 handlers inside the existing guard stack,
  trusted-workspace gate before any server starts, index progress/diagnostics on the event bus. UI:
  pure quick-open ranking + diagnostics/index view-models (13 Vitest) and a Search sidebar over the
  loaded tree (2 new Playwright journeys, Chromium+WebKit; 16/16). **Measured** on this host at 20k
  files: build 38.3 s, `code.db` 187 MiB, content rank p95 12.5 ms, rank+snippets p95 25.7 ms,
  symbol 0.28 ms, path 0.16 ms. **Recorded deviations/limits:** no DAP crate (step 8b by research
  E85); SCSS/LESS grammars dropped (MSVC build failure) and grammar ABI/query goldens cover the
  rest; FTS5 constraints forced `content(path,text)` and single-line DDL; the index is built on
  demand and not yet watcher-subscribed (step 9); engine content/symbol search is not yet a shell
  command (needs regenerated bindings), so the UI search is tree-based quick open; the 100k build/
  search/size budget stays a nightly item because the fs boundary's secret classifier + digest cost
  per file dominates this measurement. Details, gates and the step-9/8b hand-off:
  [`scaffold-step8-evidence.md`](scaffold-step8-evidence.md).
- **Next: step 9 — terminal** (vendor `terminald`, xterm.js, the survive proof), with the step-8
  hand-off list first (watcher→index wiring, shell search commands + bindings, diagnostics badges,
  100k nightly budget, 8b DAP).
