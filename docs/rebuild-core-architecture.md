# Rebuild core architecture: processes, crates, editor, terminal, agents, computer use, storage, platform, verification

*2026-12-02. The core-architecture foundation for the from-scratch codedon: an agentic coding IDE for
Windows and macOS. This document decides the process model, the Cargo workspace, the editor/text
stack, the terminal layer, the agent layer, computer use, storage, platform services, and how the
codebase is kept honest. It is the companion to `docs/rebuild-ui-foundation.md` (UI framework, owned
separately) and it updates `docs/DECISIONS.md`.*

**Evidence tags used throughout** — the same rule the previous repository ran on:

| tag | meaning |
| --- | --- |
| `[VERIFIED]` | checked against a crate's published metadata or a licence file, and the check is named |
| `[MEASURED]` | a number produced by a command on real hardware, quoted with its source |
| `[PAIR]` | read from a first-party or third-party source document; the path is cited |
| `[INFERENCE]` | my engineering judgement from the evidence above; not observed |
| `[PLANNED]` | a decision that is not yet true of any code, because no code exists yet |
| `[UNVERIFIED]` | the fact is assumed and **must be discharged** at the scaffold step named |

**Method.** Read first, decide second. Sources, in order of weight:

1. The previous implementation's own measurements and audits (preserved untouched in
   `../scraplibrary`): `docs/rust-engine.md`, `docs/terminald.md`, `docs/gpui.md`,
   `docs/editor-surface-research.md`, `docs/ecosystem-adoptions.md`, `docs/receipt-design.md`,
   `docs/computer-use-research.md`, `docs/orca-terminal-research.md`, `docs/opencode-rune-adoption.md`,
   `docs/rune-adoption.md`, `docs/rustyfiles-adoption.md`, `docs/permissive-alternatives-2.md`,
   `docs/platforms.md`, `docs/process-playbook.md`, `docs/mcp-server.md`, `docs/rust-acp-plan.md`,
   `docs/competitor-dsh.md`, `docs/DECISIONS.md`.
2. The code in `../scraplibrary/{engine,desktop,tools}` — read only to inventory what is proven
   (test counts, caps, state machines, protocol constants), never copied.
3. crates.io metadata fetched during this pass (named where used).

**Two requested sources do not exist** and are substituted, not invented:
`docs/ui-framework-landscape.md` and `docs/rune-framework-assessment.md` are absent from
`../scraplibrary/docs`; the equivalents are `docs/ui-stack.md` (measured GPUI/egui/web comparison,
2026-11-26) and `docs/rune-adoption.md` + `docs/editor-surface-research.md` (Rune/GPUI portability and
the editor-surface gap analysis — whose conclusions the UI decision then superseded for the editor
layer). All four, plus `docs/gpui.md` §Accessibility, are the evidence base for the pre-UI-decision
parts of this document; §4 states what changed and why.

**Input: the UI foundation decision (taken as given).** `docs/rebuild-ui-foundation.md` decides the
shell: **Tauri 2.12 + a TypeScript web UI (Vite), CodeMirror 6 for text, xterm.js for the terminal
grid**, with Rust for the engine, PTY, LSP/DAP transport, computer use and sandbox. This document was
written in parallel and is reconciled with that decision: everything shell-independent (process model,
engine, terminal daemon, agents, computer use, storage, platform/packaging, verification) is unchanged
in substance; the sections the shell decision really determines — IPC shape, the crate list, the
editor/text layer, the UI-side platform services and the UI test strategy — are marked
**(reconciled with the UI decision)** and have been rewritten. Where a previously recorded decision is
now wrong rather than merely reshaped, the old text is replaced and the replacement says why.

**Out of scope here** (separate decision records): the UI framework itself, visual design, the
product's feature roadmap, pricing/hosting, Linux support, and any multi-user/hosted mode.

---

## 0. The decisions, in one page

| # | decision | chosen | rejected (why) |
| --- | --- | --- | --- |
| P1 | Where state lives | a **separate engine daemon** (`codedond`) owns all workspace state; the UI is a client | in-process engine (UI crash = lost sessions; no headless/CLI/MCP path); one binary per feature |
| P2 | IPC | **two hops**: webview ↔ Tauri shell over Tauri IPC (commands/channels/events), shell ↔ engine over **local HTTP/1.1 + JSON + SSE**; **the engine token never enters the webview** | gRPC (protoc + IDL, worse debuggability, no product gain); WebSocket (SSE is enough and HTTP-native); letting the webview hold the token (an XSS becomes full engine access); custom framing for control traffic |
| P3 | Terminals | **reuse `codedon-terminald`** (Orca-derived, MIT) as an out-of-process PTY daemon over its own binary protocol | Ghostty/libghostty-vt (no Windows app; Zig-0.17-only C ABI; second VT model); own VT (years); in-process PTYs (sessions die with the UI) |
| P4 | Computer use | **separate signed driver helper** + a tool contract with receipts; **native Rust** driver (Windows UIA, macOS AX + ScreenCaptureKit) | Orca PowerShell runtime (AMSI/Defender flag, PowerShell as shipped surface); Cua Driver as base (AGPL perception + FSL Spaces in the same repo); dsh-cua as base (Python runtime, third-party MCP) |
| P5 | MCP server | **`codedon-mcp`** stdio binary + a Streamable-HTTP endpoint on the engine, both **dual-era** (2026-07-28 modern + legacy) | one monolithic MCP inside the UI (not spawnable by agents); modern-only (breaks 2025-era clients) |
| P6 | Updates | Tauri updater (minisign-signed manifest, MIT) **plus** a platform-signature check of the downloaded artifact, staged, swapped at quit, roll back on failure | bespoke update client (a second trust root); electron-updater/cargo-dist (wrong install model, see §9.5) |
| P7 | Crash/restart | engine supervised by the UI with backoff and a crash-loop stop; **restarts are gated on idleness**; every interrupted job/session is marked `interrupted`/`failed`, never "succeeded" | silent auto-restart (loses the truth about a turn); never restarting (upgrades impossible) |
| P8 | Single instance | one engine per data directory, enforced by a lock file + named pipe/mutex; loser exits **20** | allowing two engines on one data dir (two writers to one SQLite file) |
| P9 | Tenancy | **single OS user, N concurrent workspaces**; every row carries `workspace_id`; no tenant-token layer in v1 | carrying the old multi-tenant token/quota layer (a hosted-mode feature; it left half the routes un-scoped) |
| W1 | Crate layering | **17 Rust crates** in 5 layers, dependencies point **downward only**; the TS UI has no product logic beyond view-models and reaches Rust only through generated bindings | a monolith shell (the previous `app.rs` was 643 KB in one file); a crate per module; hand-written TS duplicates of Rust types |
| W2 | API contract | `/v1` JSON with a version handshake in `engine.json`, a golden contract suite, and **TS bindings generated from the Rust types** (one source of truth) | unversioned routes with `501` fallbacks and a Python proxy (the old engine's migration tax); a hand-maintained TS client |
| E1 | Text engine | **none in Rust** — CodeMirror 6 owns the document, rope, IME, bidi, multi-cursor and accessibility (reconciled with the UI decision) | a Rust rope/editor/shaped renderer (the old repo's plan): it duplicates a commodity stack and re-opens bidi/a11y as research |
| E2 | Highlighting | **CodeMirror/Lezer grammars** (`@codemirror/lang-*`, MIT); no Rust highlighter is built | the Rune Highlights lexer (correct for GPUI, redundant under CM6); tree-sitter for editor colour |
| E3 | Rust-side editing | a **document/position model only**: encoding detection, file↔buffer position mapping for LSP/DAP/agents, save/conflict protocol, large-file streaming — all unit-tested | a second text model in Rust that drifts from the editor's |
| E4 | Large files | the editor handles ~50k+ lines; a **read-only streamed viewer** beyond it, and **no save truncation** ever | the old 1 MiB editable cap (honest, still a product limit) |
| T1 | Terminal core | `codedon-terminald` owns PTYs + a headless VT grid (snapshots for reattach); **xterm.js renders** (reconciled with the UI decision) | libghostty-vt (build/support); termwiz (duplicate); writing our own VT in either process |
| T2 | Terminal identity | **durable opaque session id**; presentation ids (tab/pane) live in the UI | the old "pane id is the durable key" (documented restore limits, one-pane-deep reattach) |
| A1 | Agent control | **ACP is the one protocol surface**; PTY is the surface for TUIs; no third abstraction | a bespoke "universal agent API"; an OpenCode client; scraping agent TUIs |
| A2 | Agent loop | **no first-party model loop in core**; orchestration over ACP sessions only | re-implementing a harness (compaction/presets/routing is a multi-year product, and every harness already speaks ACP) |
| A3 | Prompt queue | port the **queue/outbox** state machine (opencode-rune, MIT) into the engine | client-side queue (lost on reload); rejecting prompts while busy |
| A6 | Receipts | receipts are **derived, never authored**; agent prose is never evidence | a green check from the agent's closing message |
| C1 | Computer-use contract | **contract + receipts first**, then drivers | driver-first (unverifiable clicks, no evidence) |
| S1 | Storage | SQLite (`rusqlite` bundled, WAL) + **hand-rolled `PRAGMA user_version` migrations** | a migration crate (control); JSON files for sessions (the old design) |
| S3 | Secrets | OS credential store via `keyring`; never in SQLite, argv, or logs | encrypting secrets in the DB with a key stored beside it (theatre) |
| V1 | Verification | **model-first pure crates**, contract tests at the process boundary, fake adapters in CI, headless snapshots, real-app integration on both OSes, a claims ledger with a command per claim | "tests pass" as the only evidence |

---

## 1. The product boundary this architecture serves

codedon is **an IDE where agents do work and the human can verify it**. The core architecture exists
to make four verbs cheap and honest: *open a workspace*, *edit text*, *run an agent in a real session*,
*prove what happened*. Everything in this document is justified by one of those verbs.

Three boundary rules follow, and they are the cheapest decisions in the document:

1. **The core has no catalogue/library concept in it.** The previous product was a workspace over a
   scrap library (204 crates, 115 parts, 322 entries `[PAIR docs/ARCHITECTURE.md]`). That is a
   *content* product riding on the same IDE. In the rebuild it is at most `codedon-library`, a
   consumer crate with its own `/v1/library` routes, compiled into a product build — never a
   dependency of `codedon-core`. Otherwise the file tree, the search index and the settings model all
   grow library-shaped fields, which is what happened before.
2. **No Python in the product.** The old engine retired Python and packed its last worker into
   `codedon-tools.exe mcp` `[PAIR docs/rust-engine.md §The flip]`. The rebuild starts with zero
   interpreted runtime in the shipped tree. Node/`cargo`/`git` are only ever argv children of the
   job runner, never a route.
3. **Permissive only, enforced by machine, not by review.** Allowed: MIT, Apache-2.0, BSD, ISC, and
   public-domain-equivalent (CC0, Unlicense). Excluded from the tree and the installer: AGPL, GPL,
   LGPL, FSL, SSPL. MPL-2.0 is tolerated for unmodified dependencies only (a written exception, one
   per crate, in `deny.toml`). `cargo deny check licenses` runs on every PR and on the release
   artifact's resolved graph (§13).

---

## 2. Process model

### 2.1 The diagram

```
  ┌──────────────────────────── codedon app (one instance per user session) ───────────────────────────┐
  │                                                                                                    │
  │  ┌──────────────────────────────┐   Tauri IPC    ┌───────────────────────────────────────────────┐ │
  │  │ webview (TS)                 │◄──────────────►│ src-tauri (Rust shell)                        │ │
  │  │  views · view-models         │  invoke        │  the ONLY OS-facing layer                     │ │
  │  │  CodeMirror 6 (text)         │  Channel<u8>   │  holds the engine token (never in JS)         │ │
  │  │  xterm.js (terminal grid)    │  events        │  engine client + restart supervisor           │ │
  │  │  NO OS capability            │                │  menus · dialogs · clipboard · notifications  │ │
  │  └──────────────────────────────┘                └───────┬──────────────────┬───────────────────┘ │
  └──────────────────────────────────────────────────────────┼──────────────────┼─────────────────────┘
                            HTTP/JSON + SSE (loopback, token) │                  │ terminald protocol
                                                            ▼                  ▼ (binary-v1 frames)
   ┌────────────────────────────────────────────┐  ┌──────────────────────────────────────────────┐
   │ codedond  (engine daemon)                  │  │ codedon-terminald                             │
   │  authority: workspaces · files · index     │◄─┤  PTYs + headless VT grid                      │
   │  jobs · LSP · DAP · ACP sessions · receipts│  │  snapshots · reattach · transcripts           │
   │  MCP over Streamable HTTP                  │  │  survives the app, not the daemon             │
   └───┬───────────────┬────────────────┬───────┘  └──────────────────────────────────────────────┘
       │               │                │
       │               │                └──► computer-use helper (child, signed, inside the app bundle):
       │               │                     Windows UIA · macOS AX + ScreenCaptureKit
       │               └──────────────────► ACP adapters (child): claude-code-acp, codex-acp,
       │                                    `opencode acp`, `dsh --profile acp`
       └──────────────────────────────────► LSP servers (child, bounded pool) · DAP adapters (child)
                                            argv jobs (git, cargo, node tools) — bounded, logged, cancellable

   ┌──────────────────────┐
   │ codedon-mcp (stdio)  │   spawned by agents; thin client of the engine
   └──────────────────────┘
```

### 2.2 What runs where, and why

| process | instances | owns | must survive | must die with |
| --- | --- | --- | --- | --- |
| `codedon` (app) | 1 per user session (single-instance) | window, webview, **editor buffer (CM6)**, layout, keymap view state | nothing (all state is rebuildable; drafts are journaled) | its own window |
| `src-tauri` (shell) | inside the app | OS capabilities, engine token, engine client, update staging | the app | the app |
| `codedond` (engine) | 1 per data directory | workspace registry, SQLite, index, jobs, receipts, LSP/DAP children, ACP adapters, MCP HTTP | app restart; **not** upgrade (gated) | data-dir lock release |
| `codedon-terminald` | 1 per endpoint (per data dir; exit 20 on loser) | PTYs, children, headless `alacritty_terminal` grid, pending-output checkpoints | app close/crash/upgrade | host reboot, `shutdown --killSessions` |
| `codedon-computerd` | 1, spawned by the engine | accessibility connections, screenshot pipeline, action log | nothing (state is re-observable) | the engine |
| `codedon-mcp` | N (one per agent client) | nothing; a thin API client | its own agent's lifetime | agent exit |

The updater is **not** a process of ours: `tauri-plugin-updater` downloads, verifies and runs the
installer, then the app relaunches (§9.5).

The split is not symmetry for its own sake. Each boundary is load-bearing:

- **UI ↔ engine.** The UI must be restartable without killing agents, jobs or terminals — that is the
  product promise the previous terminal-daemon work delivered and the reason it mattered
  `[PAIR docs/terminald.md §8]`. Separating the engine also gives CLI, MCP and agents a surface with
  no window: the previous engine served 30+ route families and its own test suite drove the router
  in-process via `tower::ServiceExt::oneshot` `[PAIR docs/rust-engine.md §Tests]`. A single-user
  desktop app still needs a headless API because *agents are first-class clients*.
- **Terminals in their own daemon.** Two clients (UI and engine) attach to the same sessions; the
  session outlives both. The previous implementation validated this with a 47-check survive proof
  (close the window; TerminateProcess the app; relaunch; same session id, earlier output kept)
  `[PAIR docs/terminald.md §8.6]`.
- **Computer use in its own helper.** Accessibility calls block for seconds on a hung app; a driver
  must not take the IPA down; and on macOS the OS permission (TCC) is attached to a code
  identity, so the helper must be a signed, stable, embedded binary — not a JavaScript or PowerShell
  script run by the app (§7.6).
- **Engine ≠ job runner.** Long jobs (git clone, agent CLI, tool run) are argv children with streams,
  logs, cancels and process-tree kills. That was the old engine's one genuinely durable idea besides
  the receipt: `rust_jobs` rows with `interrupted` on restart, capped logs, redacted argv
  `[PAIR docs/rust-engine.md §Durable job table]`.

### 2.3 IPC **(reconciled with the UI decision)**

There are two hops, and they exist for different reasons.

```
webview (TS)  ──Tauri IPC──►  Tauri shell (Rust, in apps/codedon/src-tauri)
   invoke / Channel / listen         │  holds the engine token (never shipped to JS)
                                    ▼
                          HTTP/JSON + SSE  ──►  codedond
```

**Hop 1 — webview ↔ Tauri shell.** Tauri `invoke` commands for requests, `Channel` for streaming
bytes (terminal output, event fan-out), `listen` for app events. Reasons this is not optional:

- **the engine token never enters the webview.** A XSS or a malicious npm dependency inside the webview
  cannot read the token, cannot address the engine directly, and can only call the commands the shell
  exposes. That is a real boundary, unlike a token in `localStorage`.
- the shell already exists as the only OS-facing layer (menus, dialogs, DnD, deep links), so it is the
  natural place for the engine client.
- the webview's origin is not a normal HTTP origin (`tauri://localhost` / `http://tauri.localhost`), so
  making the webview an HTTP client of the engine would force CORS + a special-case Origin rule in the
  engine's CSRF defence. Proxying in Rust keeps the engine's rule simple: **only the shell talks to it**,
  and no `Origin` header is ever present.

Command surface (generated bindings, not hand-written): `engine_health`, `workspace_list/open/close`,
`fs_read/write/list/watch`, `search`, `git_*`, `lsp_*`, `dap_*`, `agent_*` (session/prompt/queue/
permission), `terminal_*` (attach/input/resize/scrollback), `receipt_*`, `computer_*`, `settings_*`,
`secret_*` (never returns the value, only a handle). Streaming: one `Channel<Vec<u8>>` per terminal
pane and one `Channel<ApiEvent>` for the engine's SSE fan-out.

**Hop 2 — shell ↔ engine: local HTTP/1.1 + JSON, bearer token, SSE for events.**

| aspect | decision |
| --- | --- |
| transport | `axum` **0.8.9** (MIT) + `tower-http` **0.7.1** (MIT) on `tokio` **1.54.1**, bound to `127.0.0.1:0` (ephemeral port), HTTP/1.1 only, no TLS. A Unix-domain-socket / named-pipe binding on both OSes is a later addition for same-user tools (MCP, CLI); the wire format does not change. *(updated by research E1)* |
| discovery | `<data-dir>/engine.json`, mode `0600`: `{pid, port, token_path, contract_version, started_at, version}`. Written atomically after bind, before serve; removed on clean shutdown. Read only by the shell, the CLI and `codedon-mcp`. The token itself lives in the sibling `engine.token` (`0600`, 32 random bytes hex, rotated every start), and `engine.json` carries only its path. *(updated by research E1/E6; token split at scaffold step 3)* |
| auth | `Host` must be exactly one of the bound loopback forms (`127.0.0.1:<port>`, `localhost:<port>`) — a custom guard, because `tower-http` has none and DNS rebinding is a Host problem. `Origin`/`Sec-Fetch-Site` are enforced by `tower_http::csrf::CsrfLayer` (the Go 1.25 `CrossOriginProtection` scheme: safe methods, trusted origins, `same-origin`/`none`, both-absent, and `Origin`-authority == effective Host). Implemented order: host guard → bearer token → contract header → CSRF → body guards, so a foreign `Host`, a bad token, a wrong contract and a foreign `Origin` are each refused **before any side effect** (the inherited §2.3 requirement; "before auth" is satisfied in the sense that matters — before any handler). The shell/CLI/MCP send no `Origin` and pass the both-absent rule by design. *(updated by research E2; order as implemented at scaffold step 3)* |
| events | Bounded **single** event ring for all topics (a topic is a filter, not a ring per topic): at most 4,096 frames **and** at most 32 MiB of serialised payload, evicting the oldest on either bound, with a 64 KiB per-frame publish cap. The ring stores **frames** — an `EventEnvelope` or a **replayable `SseGap`** — so a loss is never silence. The SSE `id:` and the `Last-Event-ID`/`?after` cursor are the envelope's **`EventId` (UUIDv7)**, not a per-run integer; `seq` stays inside the envelope for ordering and dedupe. Replay subscribes to the broadcast first, snapshots the ring, then streams replay + live with `seq` dedupe. A cursor older than the run yields `gap{reason:"engine_restarted"}`, an evicted one `gap{reason:"replay_window_exceeded",oldest_id,newest_id}`, a lagged receiver `gap{reason:"dropped",dropped:N}`, and a watcher lapse a replayable `gap{reason:"watcher_rescan"|"watcher_overflow"|"rescan_required"}`; a cursor this run never issued is 400 `event_cursor_invalid`. At most **8** concurrent subscribers (the 9th is 503), `GET /v1/events` is **outside** the request-timeout layer, keep-alive is 15 s and frames carry `retry: 3000`. *(updated by research E26; implemented at scaffold step 5)* |
| errors | one envelope: `{error:{code:"snake_case", message, retryable, details?}}` + a closed code vocabulary in `codedon-api`. HTTP status is a projection of the code, not the source of truth. The shell wraps the same envelope in its IPC error type, so the UI sees one shape. |
| versioning | `/v1/` path prefix. The shell refuses to drive an engine with a different **major**, and the UI shows the version pair with a "quit and update" action. Minor versions are additive-only, enforced by a schema-diff gate in CI. |
| body bounds | 16 MiB request cap, 1 MiB per-file write, 64 KiB per event payload; a **30 s total request deadline** (not an idle timeout, so a trickled body cannot sit forever) and 120 s per-request budget for the longest legitimate route. Oversize is a typed `payload_too_large`, never a truncated success. At scaffold step 3 the cap is axum's `DefaultBodyLimit` (enforced by every body extractor) and the deadline is `tower_http::timeout::TimeoutLayer`: tower-http 0.7's dedicated request-body layers change the request body type and therefore cannot wrap an axum `Router` (research risk Q2, drilled at step 3). *(updated by research E4 with the Q2 mitigation)* |

**Contract revision 3 (scaffold step 5, research E36).** The event design forced four additive wire
changes: a typed `SseGap` frame with a closed six-value `GapReason` vocabulary (so the UI never
hand-parses gaps), `EventsReplayResponse.gap`, the `POST /v1/workspaces/{id}/trust` route (create-time
trust could not express "open untrusted, then trust"), and the optional `FileMeta.sensitive` /
`FileEntry.ignored` flags (so the UI warns/dims without re-implementing product rules in TS). The
event-type filter is a **comma-separated** list on the query wire (`types=file.changed,file.renamed`)
because `serde_urlencoded` cannot build a `Vec` from repeated parameters, and `/v1/health` gained
optional core counters (`CoreHealth`) for `doctor`. Schema revision 3 was re-blessed once, at step 5.

**Rejected, with reasons.**

- *Webview as a direct HTTP client of the engine.* It requires shipping the token into JS, or a
  cookie/session scheme the engine must trust; it drags CORS and a webview-specific `Origin` exception
  into the security model; and it makes the token reachable by any XSS. Rejected.
- *gRPC / tonic.* Needs `protoc` in every dev and CI environment, a second IDL beside the Rust types,
  and binary wire debugging; it buys streaming and codegen we already get from serde + SSE + Tauri
  channels. Nothing in the product needs bidirectional streaming once terminals use their own protocol.
- *WebSocket.* SSE covers server→client; client→server is ordinary requests; the webview's own boundary
  is Tauri IPC. A third transport would be a third auth path.
- *Named pipes / Unix sockets for the control API.* Both are **allowed later** as an additional binding
  for non-shell clients (CLI, MCP), scheduled after step 3, and both are already used by
  `codedon-terminald`. Loopback HTTP is
  chosen first because every debugging tool on the machine speaks it (`curl`, `xh`, a test harness),
  and the old engine's security-parity harness is built on exactly this `[PAIR docs/rust-engine.md]`.
  The later binding needs no crate (`tokio::net::UnixListener`, `tokio::net::windows::named_pipe`,
  `hyper_util`) and the wire format is identical; the one documented exception is that a local-socket
  request has no `Host`, so the host guard treats "transport = local socket" as an explicit allow
  case, not a bypass. *(updated by research E5)*
- *`axum-extra`.* Rejected: the only thing it would give this engine is a typed `Authorization`
  extractor, which is ten lines over `HeaderMap`; the token check needs this engine's constant-time
  secret type and audit log anyway. *(updated by research E5)*
- *`tower_governor` / `governor` rate limiting.* Rejected: a per-IP, keyed stateful limiter means
  nothing with exactly one loopback peer, and the threat model is "the same OS user".
  *(updated by research E5)*
- *One shared memory / in-process engine (inside `src-tauri`).* Rejected with P1: agents, CLI and MCP
  need the engine with no window; a UI crash must not kill agents. The honest cost of the two hops:
  nothing on the editor's keystroke path crosses either hop — **CM6 owns the buffer locally in the
  webview**, saves are explicit or debounced through the shell, and the engine is the authority for
  on-disk content, external changes and conflict detection (§4.1).

`[VERIFIED]` the hop-2 pieces exist and are maintained, and are now pinned exactly:
`axum` **0.8.9** (MIT), `tower-http` **0.7.1** (MIT), `tokio` **1.54.1** (MIT), `serde_json`
(MIT/Apache-2.0) — the old engine's stack with pinned versions, chosen after the 2026-12-02
component pass (*updated by research E1*). Tauri 2.12.x is MIT/Apache-2.0
`[VERIFIED docs/rebuild-ui-foundation.md]`.

### 2.4 Crash and restart semantics

| event | behaviour |
| --- | --- |
| UI crashes / is killed | engine keeps running; terminals keep running; on relaunch the UI re-reads `engine.json`, reconnects, replays events from the last seen `id`; layout and unsaved buffer drafts are restored from the crash-draft journal (§8.1, §8.7 S4). |
| engine crashes | UI detects the closed SSE + failing health, shows one non-blocking banner ("engine restarting…"), respawns with backoff **1 s, 2 s, 4 s, 8 s, 16 s, 30 s cap**. Five failures in 60 s → stop retrying, show a dialog with the log path, the last 20 stderr lines and a **Copy diagnostics** button. Never a silent loop. |
| engine restart, after | startup reconciliation: every `queued`/`running` job → `interrupted` with a reason; every ACP session without a live adapter → `closed` (and any prompt that was `sending` settles `failed`: "the engine stopped while this prompt was being delivered; retry it" — the old, proven rule `[PAIR docs/agents.md §Persistence]`); every receipt mid-`collect` → `unassessable/EVIDENCE_INTERRUPTED`; LSP/DAP children are gone and are lazily restarted. |
| engine upgrade | the udpater stages the new build; the UI offers "Restart to update"; the restart is **deferred while any agent turn, job or unsaved buffer transaction is active**, with the reason shown. If the user forces it, sessions are marked `interrupted` honestly. |
| terminald dies | UI marks every daemon-backed pane `session lost` and offers a fresh shell; layout restores; scrollback tail is replayed with a banner that the process is gone. `[PLANNED]` protocol gains a minor-version range so a new UI can talk to an old daemon during an upgrade window instead of an exact-match refusal (today: exact match, `[PAIR docs/terminald.md §5]`). |
| computerd dies | engine restarts it on next `computer_*` call; no state to lose; the action log is flush-per-action. |

**Restart gating is a product decision, not a convenience.** An agentic IDE's worst failure is losing
work that the user believes is running. The UI must be able to say *why* it is not restarting yet.

### 2.5 Single instance

- **Engine.** Before serving, `codedond` takes an exclusive `fs4` file lock on
  `<data-dir>/engine.lock` (`LockFileEx` on Windows, `flock` on macOS — one safe API, no `unsafe` in
  first-party code). The lock is released by the kernel when the process dies, so **stale locks
  cannot exist** and no nonce/start-time inference is needed. A second engine on the same data dir
  exits **20** (the terminald convention) after naming the owner from `engine.json`. `engine.json`
  is a discovery hint: `pid` is informational, and **no code path signals or kills a pid** —
  `codedond stop` is `POST /v1/shutdown` with the bearer token. `doctor` prints lock state, resolved
  paths and the contract pair. *(updated by research E6; implemented at scaffold step 3)*
- **App.** `tauri-plugin-single-instance`: a named mutex on Windows and a bundle-id lock on macOS. A
  second launch does not open a window: the plugin forwards `argv` (files, folder, `codedon://` URL) to
  the running instance through the registered callback and exits 0. If no instance answers, it becomes
  the instance.
- **Terminal daemon.** Already owned by terminald (one per endpoint, exit 20) `[PAIR docs/terminald.md]`.
- **Computer helper.** Owned by the engine; a second helper refuses because its IPC endpoint is
  already held (same pattern).

Why not "just let two UIs share one engine"? Nothing forbids it, and the API already supports it
(multi-client is a terminald property and an engine property). But two *UI* instances duplicate the
editor buffer for the same file and produce two writers to one path. One UI per user session; the
engine's multi-client support is for CLI/MCP/agents, which is where it pays.

### 2.6 Workspace tenancy

**Decision: single OS user, N concurrent workspaces, `workspace_id` on every persisted row, no
tenant-token layer.**

- A *workspace* is a registered directory (git repo or plain folder) with a stable id `ws-<12 hex>`.
  Roots are resolved server-side from that id — a client never sends a path that is trusted
  `[PAIR docs/rust-engine.md §Security parity]`. Path algebra (absolute ↔ root-relative ↔ URI ↔
  display) lives in `codedon-model` and is the single place that normalises, so no route re-invents it.
- **Root identity is volume-sensitive, not platform-named.** The registry probes each volume once
  (in memory, keyed by volume) for case-insensitivity and Unicode-normalisation-insensitivity and
  computes a comparison key: NFC-normalised **only** where the volume is normalisation-insensitive
  (macOS), never on Windows (where NFC and NFD are two distinct files — measured); case-folded where
  git `core.ignorecase` or the volume says so. The durable duplicate guard stays the step-4
  `workspaces.root_path UNIQUE` index over the **canonical on-disk path**; the registry additionally
  re-checks `(volume serial, file index)` from `file-id`, so junctions/aliases are duplicates and
  **step 5 needs no migration**. Registration refuses drive/filesystem roots, system trees, the home
  directory itself, the data directory (and its ancestors/children), non-directories and duplicates;
  limits are 64 registered / 8 open; nested workspaces are allowed and the **deepest** matching root
  wins event attribution; trust is a separate `workspace_trust` row and does not carry over when the
  folder moves; display uses the canonical on-disk case, never the client's string. *(updated by
  research E37)*
- Multiple workspaces are live at once because the product is parallel-agent work: an agent in
  worktree A while a test run happens in B. Each workspace has its own index DB, settings overrides,
  terminal session namespace, receipts directory and job log directory.
- The old multi-tenant token/quota layer `[PAIR docs/rust-engine.md §Multi-tenant layer]` is **not**
  rebuilt in v1. It existed for a hosted mode; it was also incomplete (12 route families still
  answered `501 tenant_scope_not_migrated`). The rebuild keeps `workspace_id` (so a future hosted
  mode is additive) and does not pretend to have a tenant boundary it does not enforce. The trust
  boundary in v1 is **the OS user**, stated in the security model, not implied.

### 2.7 Process-model ADRs

**P1 — separate engine daemon.** *Chosen:* out-of-process engine, UI is a client.
*Rejected:* single process (crash kills agents; no headless surface; every UI feature needs an API
anyway), one process per panel (state duplication).
*Why:* agents, terminal sessions, jobs and the index must outlive a window; agents and MCP clients
must reach the same state without a window; the previous engine proved the API shape is workable
(benchmarked: 0.55–0.57 s startup, warm hover 2.8 ms vs Python's 9.5 ms `[MEASURED docs/rust-engine.md §Measured benchmarks]`).
*Falsifier:* if in practice every UI action becomes an HTTP round-trip that hurts interactivity, add
an in-process **read cache** in the UI (never a second writer) before reconsidering the boundary.

**P2 — two hops.** §2.3. *Chosen:* Tauri IPC (webview ↔ shell) and loopback HTTP/JSON + SSE
(shell ↔ engine), with the engine token only in the shell. *Rejected:* letting the webview hold the
token and call the engine directly (an XSS becomes full engine access; CORS + a webview `Origin`
exception in the CSRF rule); gRPC; WebSocket; private framing. *Why:* debuggable, one error/event
vocabulary, and the narrowest capability surface for a webview UI.
*Falsifier:* a measured case where the extra hop dominates a user interaction (then the shell caches,
never the webview talking to the engine).

**P3 — terminals in their own daemon, reused.** §6. *Falsifier:* terminald's protocol cannot survive
an upgrade window without killing sessions *and* that cost is unacceptable in practice.

**P4 — computer use in its own signed helper.** §8. *Falsifier:* TCC grants attach to the helper's
bundle id in a way that cannot be made stable across updates (then the driver moves into the main
app's process, accepting the freeze risk).

**P7 — gated restarts.** *Chosen:* as specified. *Rejected:* silent restart; never restart.
*Why:* honesty about interrupted work is a product value; a silent restart is how an agent IDE
loses the user's trust once. *Falsifier:* users report the gate as an obstacle more than a protection
— then default to "restart when idle, notify", keeping the gate only for active turns.

**P8 — one engine per data dir, exit 20.** *Falsifier:* legitimate multi-user/multi-session desktop
use on one account becomes a product requirement (e.g. a shared machine) — then the data dir becomes
per-profile and the discovery file gains a profile selector; the lock stays.

**P9 — single-user tenancy in v1.** *Falsifier:* a hosted or shared-machine requirement lands before
v2; the schema is ready (`workspace_id` everywhere) but the token/quota layer would be new work, not
a refactor.

---

## 3. Cargo workspace and crate layout

### 3.1 Layout **(reconciled with the UI decision)**

```
codedon/
  Cargo.toml                  # [workspace] — resolver = "3", shared lints, pinned profiles
  rust-toolchain.toml         # one stable version for both OSes, pinned by SHA
  deny.toml                   # licence allow-list + banned crates (AGPL/GPL/FSL/SSPL)
  package.json / pnpm-lock.yaml   # the web UI's dependency tree (audited separately, §12.3)
  crates/
    model/          codedon-model        ids · paths · workspace · file · diff · session · receipt types
    api/            codedon-api          /v1 wire contracts + error codes + event envelope + TS binding export
    document/       codedon-document     encoding detect · position mapping (UTF-16/UTF-8/line, LSP/DAP) ·
                                         save/conflict protocol · large-file streaming for the viewer
    receipt/        codedon-receipt      receipt/1 model + verdict engine + admissibility (pure)
    storage/        codedon-storage      SQLite schema · migrations · write-behind · journal · receipts store
    config/         codedon-config       settings layering · JSONC + schema · keymap model · SecretRef
    terminal/       codedon-terminal     terminald client facade · pane-tree/geometry data · paste judge · restore record
    agents/         codedon-agents       ACP client · session machine · queue/outbox · policy · fs gate · adapters
    computer/       codedon-computer     tool contract · receipts · safety tiers · driver client
    lsp/            codedon-lsp          LSP client pool · registry · config · edit safety
    dap/            codedon-dap          DAP client · adapter detection
    index/          codedon-index        FTS5 code index (walker, symbol extraction, search)
    platform/       codedon-platform     Rust OS services: data paths · keychain · volume detection · reveal ·
                                         engine single-instance lock (menus/clipboard/dialogs/notifications/DnD/
                                         deep links live in the Tauri shell, §9)
    core/           codedon-core         workspace registry · fs boundary · jobs · events · git · tasks
    engine/         codedond (bin) + lib  axum server · supervision · lifecycle · CLI · MCP HTTP
    mcp/            codedon-mcp (bin) + lib  dual-era MCP tools/resources over the API
  vendor/
    terminald/      codedon-terminald    vendored (MIT, Orca) — daemon + client library
  apps/codedon/                          the desktop app (Tauri 2)
    src/                                 TS web UI (Svelte 5 or React 19 + Vite): shell, palette, editor (CM6),
                                         terminal (xterm.js), diff, agent chat, receipts — view-models only
    src-tauri/                           Rust: the ONLY OS-facing layer + the engine client (holds the token)
  tools/                                 packaging, verification, release, benchmark harnesses
  docs/                                  decisions + research
```

**16 first-party Rust crates** (two of them binaries) + 1 vendored crate + the Tauri app (TS views +
a thin `src-tauri` Rust shell). The count is set by dependency direction and testability, not
tidiness. Compared with the pre-UI-decision sketch, `codedon-text`, `codedon-editor`,
`codedon-highlight` and `codedon-update` are **not built at all**: CodeMirror 6 owns text and
highlighting, and the Tauri updater owns update staging (E1–E3, P6). `codedon-document` keeps the
small Rust slice that the engine genuinely needs.

Scaffold step 3 created `crates/engine` (package `codedond`, lib + bin) with **no new crate on the
list**: the lock/file-mode helpers stay local to the engine until `codedon-platform` arrives with
its own step. *(updated by research E14)*

### 3.2 The crate graph (edges point at dependencies)

```
   apps/codedon/src-tauri (Rust shell)          apps/codedon/src (TS web UI)
        │        │        │        │                    │ generated bindings only
        ▼        ▼        ▼        ▼                    ▼
      api   platform  terminal  agents              codedon-api (types, via codegen)
        │        │        │        │
        ▼        │        │        │
      model ◄────┴────────┴────────┘
        ▲
        │  ┌─────────────┐ ┌────────────┐ ┌──────────┐ ┌───────────┐ ┌──────────┐
        ├──┤ receipt     │ │ config     │ │ storage  │ │ index     │ │ document │
        │  └─────────────┘ └────────────┘ └──────────┘ └───────────┘ └──────────┘
        │        ▲                ▲            ▲            ▲            ▲
        │        └────────────────┴────────────┴────────────┴────────────┘
        │                         │
        │                   ┌─────┴──────┐   ┌─────────┐ ┌──────┐ ┌──────────────┐
        └───────────────────┤ core       │◄──┤ agents  │ │ lsp  │ │ dap          │
                            └─────┬──────┘   └─────────┘ └──────┘ └──────────────┘
                                  ▼
                            engine (bin)  ──► api (serve) · mcp · computer
```

**Hard rules, enforced by a CI check (`tools/check-dag.rs` or a `cargo metadata` script):**

1. `codedon-model` depends on nothing but serde/uuid/thiserror-class crates. It is the vocabulary.
2. Only `src-tauri` and `engine` may depend on feature crates; feature crates never depend on
   `engine`, `src-tauri` or the UI.
3. `codedon-api` may not depend on `codedon-core` (a client must not link the server), and `src-tauri`
   may not depend on `codedon-core` at all. If the UI needs data, it is in the API or the UI computes it.
4. No crate may take a dependency on both `codedon-terminald` and `codedon-agents` except the
   composition roots (`engine`, `src-tauri`).
5. A "pure" crate (`model`, `document` mapping half, `receipt`, `config` merge, `index` query building,
   the queue/policy half of `agents`) may not touch the filesystem, network or clock directly; IO is
   injected through a trait defined in that crate. This is what makes the Rust tests fast and the
   fakes honest.
6. **No product logic in TypeScript beyond view-models and reducers**, and no UI framework imports in
   `src/lib/**` view-model code (so it is testable with Vitest and portable to the fallback shell).
   This is the UI decision's rule, adopted here as a crate-graph rule.

### 3.3 Crate responsibilities, tests, and licence

| crate | responsibility (owns) | must not do | tests in the old evidence base | licence |
| --- | --- | --- | --- | --- |
| `codedon-model` | ids (`ws-`, `sess-`, `rcpt_`, `job-`), path algebra, workspace/file/diff types, session + receipt vocabulary | IO, formatting | — (new) | MIT OR Apache-2.0 |
| `codedon-api` | `/v1` request/response/event types, typed client, error code vocabulary, version handshake | business logic | old route-shape tests are the source of the contract (`tests/*` in `engine`) | MIT OR Apache-2.0 |
| `codedon-document` | encoding detection (BOM/UTF-16/chardetng), position mapping between UTF-16 (CM6/LSP), UTF-8 (Rust) and line/column, save/conflict protocol (`base` stamp + revision → ok/conflict_external/conflict_base), three-way merge inputs, large-file streaming for the read-only viewer | owning a buffer or a rope (CM6 does); rendering | rustyfiles `textload` discipline (5 tests, chunked line index) `[PAIR docs/rustyfiles-adoption.md]` | MIT OR Apache-2.0 |
| `codedon-receipt` | receipt/1 model, verdict derivation, admissibility, reason codes, in-toto export | running commands | 23 unit + 15 integration tests, 8 fail-closed cases `[PAIR docs/rust-engine.md §Verification receipts]` | MIT OR Apache-2.0 |
| `codedon-storage` | schema, migrations, write-behind, crash-draft journal, receipts store, session log index | decisions about what a workspace is | storage tests in `tests/receipts.rs`, job-table tests | MIT OR Apache-2.0 |
| `codedon-config` | settings layering + schema, JSONC, keymap resolution, `SecretRef` | talking to the OS keychain directly (that is `platform`) | settings/keymap tests in the old desktop | MIT OR Apache-2.0 |
| `codedon-terminal` | daemon client facade, pane-tree model, size/geometry, paste-judge, restore record | owning PTYs | 26 terminald tests + survive proof; paste-guard tests `[PAIR docs/terminald.md §11, docs/opencode-rune-adoption.md]` | MIT OR Apache-2.0 |
| `codedon-agents` | ACP client + session machine, prompt queue/outbox, permission policy, `fs/*` gate, adapter registry, event ring, annotations | a model loop; provider SDKs | 44 ACP integration tests + queue tests `[PAIR docs/rust-engine.md, docs/agents.md]` | MIT OR Apache-2.0 |
| `codedon-computer` | tool contract, receipt mapping, safety tiers, driver protocol client | platform accessibility calls (that is the helper) | new; contract tests | MIT OR Apache-2.0 |
| `codedon-lsp` | client pool, server registry/detection, project config, edit safety (rename/code-action apply) | UI rendering | 25 + 18 + 11 tests `[PAIR docs/rust-engine.md §Language server routes]` | MIT OR Apache-2.0 |
| `codedon-dap` | DAP client, adapter detection, session | UI rendering | `debugger.md` plan; new | MIT OR Apache-2.0 |
| `codedon-index` | walker, FTS5 schema, symbol extraction, search ranking | serving HTTP | code-index goldens vs the old implementation `[PAIR docs/rust-engine.md]` | MIT OR Apache-2.0 |
| `codedon-platform` | Rust OS services for the engine and shell: data directories, keychain, volume detection (network-share refusal), reveal, engine single-instance lock, process identity. The **UI**-facing services (menus, clipboard, native dialogs, notifications, DnD, deep links) are Tauri plugin calls in `src-tauri` (§9.2–9.3) | window/GPU; product policy | path/resolve tests (`resolve_data_dir(platform=…)`, 44 checks) `[PAIR docs/platforms.md]` | MIT OR Apache-2.0 |
| `codedon-core` | workspace registry (ids, marker file, volume-sensitive root keys, trust, limits, open/close), confined fs boundary (canonical containment, symlink/junction refusal, VCS/secret policy, 1 MiB write / 4 MiB read caps, atomic writes, SHA-256 digests), **one watcher supervisor** (`notify` 9 + `notify-debouncer-full` 0.8, custom bounded lazy `FileIdCache`, `Flag::Rescan` → rescan + gap), event bus (ring of frames, broadcast fan-out, gap classification), and (step 5b) argv-only git + the job runner. The registry is a **model-only state machine**: it emits `RegistryCommand`s and the engine persists them. | serving HTTP, rendering, naming a storage/API type | route-level parity is the spec source | MIT OR Apache-2.0 |
| `codedond` (engine) | axum server, lifecycle, supervision, CLI (`serve/status/stop/doctor`), MCP HTTP mount | business logic that belongs in core | `tower::ServiceExt::oneshot` in-process router tests `[PAIR docs/rust-engine.md]` | MIT OR Apache-2.0 |
| `codedon-mcp` | dual-era MCP tools/resources, stdio + HTTP transports | state | MCP verify round-trip tests, 21 tools/5 resources/4 templates `[PAIR docs/mcp-server.md]` | MIT OR Apache-2.0 |
| `codedon-terminald` (vendored) | PTYs, headless VT grid, snapshots, protocol | UI rendering | 26 tests `[PAIR docs/terminald.md §11]` | **MIT** (Orca, Copyright (c) 2026 Lovecast Inc.) |

`[VERIFIED]` every first-party licence above is the same dual licence the previous repository used for
its own crates (`engine/Cargo.toml`, `desktop/gpui/Cargo.toml`: `license = "MIT OR Apache-2.0"`).

### 3.4 Workspace conventions that are decisions, not taste

- **One toolchain, pinned** (`rust-toolchain.toml`), one MSRV policy: the MSRV is the current stable
  minus 1 release, checked in CI, because a desktop product controls its own compiler.
- **`[workspace.lints]`**: `unsafe_code = "forbid"` for every pure crate; `deny` for
  `undocumented_unsafe_blocks`, `dbg_macro`, `todo`, `unimplemented`, `mem_forget`; `clippy::all` at
  warn but `-D warnings` in CI. The old tool crates already ran this set `[PAIR tools/terminald/Cargo.toml, tools/computer/Cargo.toml]`.
- **Release profile per platform**, not per crate: `lto = "fat"`, `codegen-units = 1`, `strip =
  "symbols"`, **`panic = "unwind"`** for the shipped binaries, and a **separate `profiling` profile**
  with symbols so crash dumps are usable. Rationale for `unwind`: `codedond` is a long-lived daemon
  whose availability is the product promise (§2.4); with `abort` a panicking handler kills every
  in-flight agent turn, job and SSE stream and `tower_http::catch_panic` cannot answer with the error
  envelope. Measured cost of the change on the step-3 server binary with `lto="fat",
  codegen-units=1, strip="symbols"`: **1,009,152 B vs 596,992 B (+41 %)**. If a future single-window
  helper has no state worth preserving, it can opt into `abort` in its own profile — not the shared
  one. *(updated by research E8)*
- **`--locked` everywhere**, and a lockfile-drift CI job: a PR that changes `Cargo.lock` without a
  `deny.toml`/licence-table update fails.
- **Vendored crates keep their own `LICENSE`, `README`, upstream tests and a `SCRAP-*.md`-style
  provenance note** (upstream repo, commit, copyright, what was renamed). This is the rule the old
  repo enforced for Orca and Rune `[PAIR docs/terminald.md §11, docs/rune-adoption.md]`; the rebuild
  inherits it verbatim.

### 3.5 Workspace ADRs

**W1 — 16 crates, downward-only, one language per job.** *Chosen:* as listed; Rust owns logic and OS
access, TypeScript owns views and view-models, generated bindings are the only bridge.
*Rejected:* one `codedon` crate (the old monolith made the pure models hard to test and the 643 KB
`app.rs` un-reviewable); a crate per module (ceremony); product logic in TS (an untyped mirror of Rust
rules that drifts, and it would make the shell fallback a rewrite instead of a re-host).
*Why:* a from-scratch rebuild's only durable advantage is structure; every pure crate is a unit-test
surface an agent can be held to, and the TS/Rust seam is narrow enough to test exhaustively.
*Falsifier:* three or more crates with under ~800 lines that exist only to satisfy the diagram — merge
them; or a Rust rule re-implemented in TS because the IPC shape was inconvenient — fix the command,
not the boundary.

**W2 — `/v1` + handshake + contract goldens.** *Chosen:* typed API crate as the single source of the
wire, version in `engine.json`, golden suite in CI. *Rejected:* unversioned routes with a proxy
fallback (the previous engine carried a `--python-engine` proxy and route-parity tables as permanent
tax); OpenAPI-only (a second source of truth).
*Why:* the old engine's port succeeded because it had 622–655 tests and Python-generated goldens
`[PAIR docs/rust-engine.md §Tests]`; the rebuild keeps the *idea* (goldens, contract tests) and drops
the *dual implementation*.
*Falsifier:* if the UI and engine ship in one bundle and version skew is impossible in practice, the
handshake becomes a warning instead of a refusal — it never disappears.

**W3 — no interpreted runtime in the product.** *Chosen:* argv children only. *Rejected:* a bundled
Python worker (the old `codedon-tools.exe` packing was clever but is still a second runtime to
package, sign and explain).
*Falsifier:* a required format/parser has no permissive Rust library — then it is an optional tool the
app spawns and detects, never a bundled runtime.

**W4 — the library is a consumer, not a layer.** *Chosen:* `/v1/library` in a product-only crate.
*Rejected:* carrying the catalogue into `model` (pollutes every workspace type).
*Falsifier:* if the product *is* the library (a decision the product side may take), then the library
becomes its own app crate and the IDE stays generic — the direction of dependency does not reverse.

## 4. Editor and text

The previous editor was a `Vec<String>` buffer with full-buffer undo snapshots (100 max), a 1 MiB
editable cap, 1,200 rendered lines and a 256 KiB engine file body — i.e. large files were "handled" by
refusing them, and the renderer emitted one element per character
`[PAIR docs/editor-surface-research.md §8]`. The rebuild does **not** rebuild that stack: the UI
decision puts **CodeMirror 6** (MIT) in the webview, which ships the text model, multi-cursor, undo
grouping, IME, bidi (`bidiSpans`), screen-reader support, viewport virtualization and the Lezer
highlighting/parsing stack. Writing a second text engine in Rust would be a research project that
duplicates a commodity and recreates the previous product's worst gap.

What remains is the Rust side of the seam, and it is precise.

### 4.1 Decisions **(reconciled with the UI decision)**

**E1 — no text engine in Rust.** *Chosen:* CodeMirror 6 owns the document, rope, layout, IME, bidi,
multi-cursor, folds and highlighting in the webview; `codedon-document` owns only what crosses the
process boundary. *Rejected:* a Rust rope/editor/shaped renderer (the pre-UI-decision plan) — it
re-opens bidi and accessibility as research, adds a second text model that can drift from the editor's,
and buys nothing the webview does not already have. *Why this is not a loss of control:* the document
that matters (the file on disk) is the engine's, and the invariants that protect it are protocol-level
and testable in Rust (§4.1 E1.2). *Falsifier:* CodeMirror 6 fails a hard requirement on real hardware —
50k-line file editing, IME on both OSes, NVDA/VoiceOver text editing, or sub-frame input latency — in
which case the UI fallback (Rune) has its own editor and the Rust side is unchanged.

**E1.2 — buffer identity, save and conflict protocol (the part Rust owns).**
Every editor view has a `revision: u64` and a `base: FileStamp {mtime_ns, size, sha256_prefix}`
captured when the file was read. A save sends `base` + `revision`; the engine compares to disk and
answers:
`ok` (write, return the new stamp), `conflict_external` (the file changed on disk — return its content;
the UI offers *Merge* / *Reload (discard)* / *Overwrite (explicitly labelled)*) or `conflict_base` (a
stale base — the UI re-reads). **The UI never auto-overwrites an externally changed file and never
silently reloads a dirty buffer.** That rule existed in the old desktop and is kept because it is the
difference between an IDE and a text box `[PAIR docs/gpui.md §Files panel]`.
Three-way merge is computed in Rust (`similar`, Apache-2.0 OR MIT) from `base`, `theirs` (disk) and
`ours` (editor), returned as hunks the UI renders; a merge that cannot be resolved automatically
returns conflicts, never a guess.

**E1.3 — position mapping is a first-class Rust type.**
The webview speaks **UTF-16 code units** (CM6 offsets and LSP's default position encoding); Rust speaks
**bytes** and line indices; DAP speaks line/column; the index speaks bytes. `codedon-document` defines
`Position { line, utf16_col } ↔ ByteOffset ↔ CharIndex` conversions with a line index, and **every**
crossing (LSP requests, DAP breakpoints, agent edits, search results, review hunks) goes through it.
Tests: property-based round-trips on mixed ASCII/CJK/emoji/CRLF content, plus a test that a
surrogate-pair split is refused rather than silently truncated. This is the class of bug that makes an
IDE feel broken in exactly the files users care about.

**E2 — highlighting and parsing come from CodeMirror/Lezer.**
`@codemirror/lang-*` + `@lezer/*` grammars (MIT) provide incremental parsing, highlighting, folding,
indentation, bracket matching and structure for the languages we ship; the theme is a CM6 theme derived
from codedon's token roles. **No Rust highlighter is built** and the vendored Rune `codedon-highlights`
crate is *not* carried into the rebuild: it was the right answer for a Rust-rendered editor and is
redundant here (Lezer is incremental, structure-aware and shipped by the same stack that owns the text).
*What Rust still parses:* the **index** (`codedon-index`), where symbols are extracted for search and
"go to symbol" — with `tree-sitter` (MIT) and a grammar pack, or a per-language regex/heuristic
fallback where no grammar exists. That parser is offline, batched and allowed to be approximate because
its output is a search index, and it is tested against a fixture corpus.
*Falsifier:* a language the product must support has no Lezer grammar **and** no reasonable
tree-sitter grammar; then that language gets CM6 highlighting via a tree-sitter WASM bridge — a
contained, local exception.

**E3 — the editor view contract (what the app must satisfy).**
The app is responsible for: CM6 at 50k+ lines with a virtualized viewport; `EditorView.updateListener`
→ debounced engine calls (§4.1 E1.2); multi-cursor and rectangular selection (CM6 built-ins); IME via
CM6's composition handling; bidi via `bidiSpans`; a11y via CM6's screen-reader support plus labelled
regions; **no whole-file scans on the keystroke path** (features that need one — symbol lists,
format-on-save, whole-file replace preview — call the engine asynchronously and render a pending state).
These are acceptance tests, not aspirations: 50k-line file open/edit/scroll, IME composition on both
OSes, NVDA/VoiceOver text editing, and keystroke→painted latency are scored at scaffold step 7
(§14) with recorded numbers.

**E4 — large files: the editor's ceiling, then a viewer.**
CM6 handles large documents well but not unboundedly, and a webview costs memory. Three tiers:

| tier | size | behaviour |
| --- | --- | --- |
| T1 normal | ≤ 8 MiB and ≤ 400k lines | CM6, full language support |
| T2 degraded | 8–64 MiB or > 400k lines | CM6, language support and heavy extensions off (`foldGutter`, whole-doc decorations), a visible "large file: syntax features limited" note in the status bar |
| T3 viewer | > 64 MiB | **read-only streamed viewer**: the engine streams a bounded window (mmap/`pread` line reader), the UI renders it as plain text with a line-number gutter; search delegates to the engine; "open as T2 (may be slow)" is an explicit, warned action |

No tier truncates on save — ever. The thresholds are constants with a benchmark (open 10 MB / 1 M lines,
scroll, edit) that fails CI when it regresses past the recorded budget.

**E5 — LSP clients live in the engine, not the UI.**
`codedon-lsp` uses `async-lsp` 0.2.4 (`MIT OR Apache-2.0`) + `lsp-types` 0.97 (`MIT`)
`[PAIR docs/ecosystem-adoptions.md §2.11]` for protocol plumbing, and keeps the previous
implementation's product logic, which is the valuable part: server registry + detection
(`argv[0]` probe, 3 s, 60 s cache, 11 languages), project config file with validation, and
**edit-safety rules** — rename/code-action apply re-reads each file, re-applies the server's ranges,
refuses VCS/secret/outside-root targets, enforces the preview's per-file `base_sha256`, writes
atomically, and rolls a failed sweep back `[PAIR docs/rust-engine.md §Language server routes]`.
Rejected: a Rust LSP *client in the UI* (every file write would cross the process boundary from the
wrong side of the fs gate); `tower-lsp` (server framework, stale since 2023).
The engine keeps a bounded pool (5 per root, 5 total, LRU, idle reap, process-tree kill) — the same
bounds that were measured at 0.17–0.20 GiB for a trivial crate and documented as 0.5–2 GiB realistic
`[MEASURED docs/rust-engine.md §Language server routes]`.

**E6 — DAP is a first-party client on the same JSON-RPC family.**
`codedon-dap`: `Content-Length` framing (the same code shape as the LSP client), session state
machine, adapter detection (`lldb-dap`/`codelldb`, `debugpy`) with version-pinned opt-in install.
Rejected: a DAP crate (none mature/permissive enough to beat ~800 lines we control and test),
embedding GDB/pwndbg (wrong licence density of features for a code IDE; the previous survey's
`debugger.md` already scoped this to `lldb-dap` + `debugpy` `[PAIR docs/ecosystem-adoptions.md §2.2]`).
Adapters are **detected, never bundled** — a bundled LLDB is a large, signed, licensed artifact and
platform-specific; the UI shows "not installed" with the exact install hint.

**E7 — the TS/Rust seam is generated and tested, not hand-written.**
One source of truth: `codedon-api` derives the TS types and command signatures (`ts-rs` or
`typeshare`, MIT/Apache-2.0 `[UNVERIFIED — choose and verify at scaffold step 2]`), emits them into
`apps/codedon/src/lib/api/` on build, and CI fails if the checked-in bindings differ from the Rust
types. Every Tauri command has: a Rust contract test (request/response golden), a TS view-model test
with the binding mocked, and one end-to-end test through the real shell. No product rule is written
twice: if the UI needs a decision (ordering, permission answer, save policy), it is a Rust command and
the TS side only renders the result.
*Falsifier:* a UI interaction where the shell hop is measured as the dominant latency (> 16 ms p95 for
a keystroke-scoped action) — then that specific command is coalesced or the data is cached in the
view-model with an explicit staleness rule, never by moving product logic into TS.

### 4.2 Dependencies for this layer (all permissive)

**Rust side (`codedon-document`, `codedon-index`):**

| crate | version pin | licence | role |
| --- | --- | --- | --- |
| `similar` | `2.x` | Apache-2.0 OR MIT `[VERIFIED docs/rust-engine.md §Dependencies]` | three-way merge / diff hunks |
| `tree-sitter` | `0.25.x` | MIT `[VERIFIED docs/editor-surface-research.md §8]` | index symbol extraction only (not the editor) |
| `tree-sitter-<lang>` | per grammar, pinned | MIT (each grammar declares MIT) `[UNVERIFIED — check each at scaffold step 8]` | grammar pack for the index |
| `encoding_rs` + `chardetng` | `0.8` / `0.1` | MIT OR Apache-2.0 / MIT OR Apache-2.0 `[UNVERIFIED — verify at scaffold step 4]` | encoding detection (the rustyfiles `textload` approach, reimplemented) |
| `memchr` | `2.x` | MIT OR Unlicense | line scanning |
| `ts-rs` or `typeshare` | matched | MIT OR Apache-2.0 `[UNVERIFIED — choose at scaffold step 2]` | Rust → TS bindings |

**Web side (npm, audited separately — §12.3):** CodeMirror 6 packages (`@codemirror/*`, `@lezer/*`),
language packages per supported language, xterm.js, the UI framework/runtime chosen in
`rebuild-ui-foundation.md` (Svelte 5 or React 19), Vite, TypeScript, Vitest, Playwright. All MIT /
Apache-2.0 / BSD; the npm licence check is part of release, not an afterthought.

### 4.3 Editor ADRs

**E1 no Rust text engine.** *Also rejected:* embedding a *native* editor in a webview window (no
reason); keeping the old Rust editor behind a canvas (two text models, one of which would rot).
*Falsifier:* CM6 fails a hard requirement (50k lines, IME, bidi, screen reader, latency) — then the
documented fallback is the Rune shell, whose editor replaces `ui/` only; the Rust crates and all
protocols are unchanged, which is exactly why the UI seam was built this way.

**E2 Lezer, not a Rust highlighter.** *Rejected:* carrying `codedon-highlights` (redundant under CM6);
tree-sitter WASM in the webview (a second parser runtime for colour only). *Falsifier:* a required
language with no Lezer grammar and no reasonable tree-sitter fallback (§4.1 E2).

**E4 no save truncation.** *Falsifier:* none — truncation on save is a data-loss bug, not a budget.

**E5 LSP in the engine (unchanged by the UI decision).** The LSP client pool, registry, project config
and edit-safety rules stay in the engine (§4.1 E5 above); the webview only renders results. The cost
of the extra hop is real and must be measured: completion request → engine → shell → webview → painted.
*Mitigation before any re-architecture:* coalesce `didChange` (CM6 emits every keystroke), keep the
request on the engine's async executor with the 5 s `lsp_timeout` pattern, and return results as
events the shell already streams. *Falsifier:* measured completion p95 (keystroke → list painted)
above ~120 ms on a real project even with a warm server — then the shell pins a completion cache and
prefetches on prefix change; the client library and registry do not move to TS.

**E7 generated bindings.** *Falsifier:* the codegen tool becomes unmaintained → generate with a small
`build.rs` from `schemars`-style JSON Schema output; the check stays.

---

## 5. Terminal

### 5.1 Decision: keep `codedon-terminald` (daemon-side VT); render with xterm.js
**(reconciled with the UI decision)**

The previous implementation already solved the hard part — durable, out-of-process sessions — and the
solution is proven:

| property | evidence |
| --- | --- |
| out-of-process PTYs, sessions survive the UI (close, crash, upgrade) | 47-check survive proof: close window (WM_CLOSE) and `TerminateProcess`, both followed by a CLI read seeing the marker and a relaunch reattaching **the same** session id `[VERIFIED docs/terminald.md §8.6]` |
| exact ANSI snapshot + reattach | headless `alacritty_terminal` grid; `snapshotAnsi`, `scrollbackAnsi`, `rehydrateSequences`, `frameRestoreAnsi`, `outputSequence` filtering so a snapshot is never printed twice `[PAIR docs/terminald.md §5]` |
| bounding/backpressure | 2 MiB / 4,096-record pending checkpoint, 512-frame per-client queue with a 5 s write timeout, 16 MiB frame cap, 1..=1000 rows/cols `[PAIR docs/terminald.md §5.3]` |
| single instance | endpoint claim before token write; loser exits **20** `[PAIR docs/terminald.md §4]` |
| platform reality | ConPTY verified on Windows 11; Unix `SCM_RIGHTS` fd handover for upgrades, **not available on Windows** `[PAIR docs/terminald.md §10]` |
| test suite | 26 tests (20 lib incl. 14 preserved upstream, 4 client, 2 Windows integration) `[VERIFIED docs/terminald.md §11]` |

So the rebuild **vendors the crate** (`vendor/terminald`, package `codedon-terminald`, MIT, Orca
copyright header preserved, attribution table in `THIRD_PARTY.md`), and treats its protocol as a
frozen external contract (`PROTOCOL_VERSION` lives in the vendored crate; the app never re-implements
framing).

**The split the UI decision settles: two emulators, two jobs.**

| where | what | why |
| --- | --- | --- |
| daemon (`codedon-terminald`, `alacritty_terminal`) | the authoritative grid: snapshots and rehydrate sequences for reattach, scrollback, modes, OSC 7/8/7501 parsing, transcripts | a client that was away must be able to rehydrate *exactly*; that requires a server-side model, and it already exists and is tested |
| webview (`xterm.js`) | the visible terminal: rendering, input, selection, search addon, link addon, web-links, IME | it is the UI's text/grid renderer and it owns accessibility + IME in the webview, which is the whole point of the UI decision |

The bytes travel: terminald stream frame → daemon client in `src-tauri` → Tauri `Channel<Vec<u8>>` →
xterm.js `write`. On attach: `rehydrateSequences` → `snapshotAnsi` → `frameRestoreAnsi`, and DATA frames
at or below the snapshot's `outputSequence` are dropped so a snapshot is never printed twice — the
previous client's rule, moved one layer out.

`[UNVERIFIED — the single new throughput risk]` **Tauri IPC byte throughput.** The previous client fed
a native grid directly from the stream socket; now terminal bytes cross a webview IPC boundary. This
must be measured early (scaffold step 9) with a `yes`-like flood: target ≥ 10 MB/s sustained with
input latency unaffected, and a recorded number for 200×60 at 60 fps. If the Channel path is too slow,
the fallback is **daemon-side coalescing** (the daemon already batches at frame level) plus writing
larger chunks less often, then — only if needed — a local WebSocket from the shell to the webview. The
architecture keeps the choice open because xterm.js consumes a byte stream either way.

**Rejected, with reasons.**

- **Ghostty / `libghostty-vt`.** Two facts from the previous research: Ghostty's app has **no Windows
  build** and no committed date, and `libghostty-vt` is a C library whose builds require **Zig 0.17
  exactly** `[PAIR docs/gpui.md §Ghostty parity]`. Ghostty is MIT, so this is not a licence problem —
  it is a build/support problem: a native dependency with an exact toolchain for every developer and
  CI runner, plus a third VT model (daemon alacritty + xterm.js + Ghostty) to keep in sync. *Revisit
  trigger:* reflow-on-resize, kitty graphics or sixel becomes a user-visible requirement — then
  Ghostty's VT is evaluated against xterm.js' support for the same feature, and the loser leaves.
- **Writing our own VT.** The parser is the easy part; the grid semantics (wide chars, combining,
  reflow, alt-screen, modes, mouse protocols, OSC) are years of bug reports. No.
- **`termwiz` (WezTerm, MIT).** A duplicate of the adopted stack with no feature the product needs
  `[PAIR docs/ecosystem-adoptions.md §2.12]`. `wezterm-bidi` is noted as a candidate if bidi ever
  reaches the terminal.
- **In-process PTYs as the primary path.** Kept only as the honest fallback with a printed reason,
  exactly as before (daemon executable missing, spawn failed, `CODEDON_TERMINAL_DAEMON=0`).
- **Electron + xterm.js as the app shell** (the previous audited "do not copy" for Orca) is now partly
  moot: xterm.js is the renderer, but the shell stays Tauri — a WebView2/WKWebView pair, not a bundled
  Chromium `[PAIR docs/rebuild-ui-foundation.md]`.

### 5.2 Session model and identity (the one thing to change)

The previous design used the *presentation* id (`<tabId>:<leaf>`) as the daemon's durable `sessionId`.
It worked, and it produced documented restore limits: a reattach is "one pane deep", and a tab whose
argv and cwd both changed before ids were recorded cannot be matched
`[PAIR docs/terminald.md §8.3, §10]`.

**Rebuild rule: durability and presentation are separate.**
- `sessionId` = opaque, content-free, created by the client and never reused: `term-<ULID>`.
- The UI keeps a `PaneTree { leaf -> sessionId }` plus a `lastKnown {argv, cwd, title}` for display and
  for *relaunch* suggestions. Losing the tree loses the layout, never the session.
- The engine addresses the same sessions by `sessionId` for the agent tool contract.
- A workspace namespaces sessions by prefix in its own record (`ws/<id>/term/<ulid>`), so two
  windows on the same daemon never collide.

This also fixes a product honesty problem: "reattach" is a lookup by id, not a heuristic match on
argv+cwd. When the id is gone (daemon restarted, session killed), the UI says so and offers a
relaunch; it does not guess.

### 5.3 Process, attachment and persistence

| concern | decision |
| --- | --- |
| who spawns | the **shell** (`src-tauri`: spawn-or-attach at startup, 10 s budget, then in-process fallback with a printed reason) — the same shape as before, because it is the only path that works with no engine running |
| who attaches | the **shell** through its own `clientId` (it holds the daemon token and relays bytes to xterm.js); the engine attaches separately with its own `clientId` for agent tools. Both are "clients"; the daemon's per-client takeover rules apply |
| scrollback | in-memory grid in the daemon (authoritative) + a bounded raw-output recording (1 MiB) and exit facts for transcripts. Persisted *layout* + a bounded raw tail (≤ 256 KiB/tab, ≤ 1 MiB total) for post-reboot restore, with the banner "processes are gone" |
| alt-screen | never persisted as a replay; transcripts of alt-screen sessions say "raw bytes, not a faithful frame replay" |
| persistence across daemon restart | **not a property**. The daemon is not a persistence layer; a daemon crash/reboot ends processes `[PAIR docs/terminald.md §10]`. The updater must handle this: restart the daemon only when no session is in use, or warn |
| kill semantics | drop a pane = `detach` (session lives); close a tab = `kill` (session dies); quit the app = `detach` all. Three distinct verbs, three distinct outcomes |
| transcript | `getTranscript` → `codedon-transcript-<session>-<UTC>.txt` with a header naming session id, cwd, argv, start/end, exit code, retained bytes and truncation — the previous honest format, kept |

`[PLANNED]` two daemon changes the rebuild needs (small, both additive): (1) protocol negotiates a
**minor-version range** so a new UI can talk to an old daemon during an upgrade window instead of being
refused on exact match; (2) `listSessions` gains a `workspace` tag so the engine can scope agent tools
without a client-side filter.

### 5.4 Terminal UI surface **(reconciled with the UI decision)**

The **shell + xterm.js** provide: panes (binary tree per tab in the webview layout state, min-size
refusal, per-pane PTY resized on every layout through the shell), scrollback search (xterm.js search
addon), OSC 8 + path links (`@xterm/addon-web-links` plus a codedon path-link resolver), OSC 133 prompt
marks (a codedon addon/model), OSC 7 cwd inheritance, mouse/focus reporting (xterm.js handles
1000/1002/1003/1006/1004), OSC 52 **write-only** (codedon handler; reads refused and logged — a
deliberate security decision kept), copy-on-select option, bell, IME via the webview's composition
events, and a11y via xterm.js `screenReaderMode` (the UI decision's explicit reason for choosing it
`[PAIR docs/rebuild-ui-foundation.md]`).

The **bracketed-paste guard** stays a pure rule, moved to `apps/codedon/src/lib/terminal/pasteGuard.ts`
(a view-model, Vitest-tested): a multi-line/control paste asks before sending; the final line break is
stripped when the program did not request bracketed paste; a paste containing `ESC[201~` always asks —
the opencode-rune `judge`/`without_last_break` rules (MIT, adapted with attribution
`[PAIR docs/opencode-rune-adoption.md §2]`). The Rust `codedon-terminal` crate keeps the durable
records (session ids, restore record shape, geometry) so the shell and the engine agree on identity.

Rendering ceiling: xterm.js with the WebGL addon is the default renderer (`@xterm/addon-webgl`, MIT);
the DOM renderer is the fallback when WebGL is unavailable, with the difference stated in diagnostics.
The measured target is 60 fps at 200×60 and ≥ 10 MB/s sustained output (§5.1).

### 5.5 Terminal ADRs

**T1 keep terminald, xterm.js renders.** *Rejected:* Ghostty (build/support, third VT model), own VT
(years), termwiz (duplicate), a native terminal renderer (the UI decision's ground). *Falsifier:* two
or more of {reflow, kitty graphics, sixel, 100k-line scrollback at TUI throughput} become requirements
*and* xterm.js/the daemon VT is recorded as unable to meet them. Then the visual layer is replaced by
a native VT view (or a Ghostty-DLL-backed one) behind the same shell boundary — the daemon and the
protocol do not change.

**T1b Tauri-IPC byte throughput.** *Falsifier:* recorded throughput below 10 MB/s or input latency
above one frame under a flood at 200×60. Then chunking/coalescing at the shell is tuned, and if that
fails, a loopback WebSocket inside the app replaces the Channel for terminal bytes only.

**T2 durable ids ≠ presentation ids.** *Rejected:* the old pane-id-as-session-id (documented restore
limits). *Falsifier:* none expected; if the mapping proves error-prone, the fix is a stronger mapping
test, not a return to shared ids.

**T3 agent terminal tool contract.** Keep four tools — `terminal_list/read/send/wait` — with the
previous honesty rules: `send` returns a staged proof (`input_accepted` is never reported as
`turn_started`), a permission/confirmation menu is refused (`agent_prompt_blocked`), `wait --for`
exits non-zero when unsatisfied, `read` returns a cursor and says `truncated`/`lost bytes` when the
bounded tail dropped data `[PAIR docs/agents.md §The terminal agent workflow layer]`.
*Falsifier:* if agents cannot drive a TUI reliably with four verbs, add a *fifth* verb
(`terminal_send_keys` with explicit named keys), never a UI-scraping path.

---

## 6. Agents

### 6.1 The surface decision

**A1 — ACP is the protocol surface; the PTY is the TUI surface; nothing else.**

The previous repository arrived at this from two directions: its ACP engine owns adapter processes with
a full session machine, permission bridge and `fs/*` gate `[PAIR docs/rust-engine.md §ACP session engine]`,
and its terminal layer runs every interactive CLI as a *real* terminal session
`[PAIR docs/agents.md]`. Both are kept; neither is generalised into a third abstraction.

Concretely, backends are:

| backend | how it is spoken to | what it gives | what it cannot |
| --- | --- | --- | --- |
| **ACP harness** | `agent-client-protocol`-shaped JSON-RPC over stdio, spawned by the engine | typed turns, tool calls, permission requests, plan, `fs/*`, plan/available-commands updates, resume when `loadSession` | the harness must ship an ACP mode |
| **terminal CLI** | PTY in `codedon-terminald` | any CLI, no integration needed; real TUI | no typed events; status is inferred (OSC 7501/133/9/777, output patterns, exit codes) and must be labelled `declared` vs `heuristic` |
| **DSH harness** | `dsh --profile acp` → an ACP backend `[PAIR docs/competitor-dsh.md §1: shipped profiles include `acp`]` | the DeepSeek Harness agent loop, sessions, subagents, skills, MCP, approvals | nothing extra needed; it is an ACP peer |

The DSH fact is decisive for A2: the harness ships an ACP stdio profile (`dsh --profile acp`) alongside
`web/headless/sdk/acp`, event-sourced sessions with resume/fork, compaction, presets, subagents, a
durable agent-team task board, workflows, skills, plugins and an MCP client
`[PAIR docs/competitor-dsh.md §1]`. It is a 338-package plugin-tree runtime, not a library. **Re-implementing
that is not the product.**

**A2 — no first-party model loop in core.** *Chosen:* codedon orchestrates agents; it does not call
models. *Rejected:* building an in-house harness (competes with every partner, owns prompt/model/
compaction churn, and the model surface changes monthly); hosting a chat panel that *is* the agent
(the old product's explicit non-goal, and it makes the tool the vendor of the intelligence).
*What this still allows:* **orchestration** — a supervisor that creates child ACP sessions, gives them
each a worktree, a prompt and a receipt obligation, and reports. That is a workflow engine over
sessions, and it does not need a model client.

*Falsifier:* if ACP coverage collapses (adapters stop shipping) then the terminal backend is the
fallback and no architecture changes; if the product genuinely needs a model call (e.g. a local
summariser for annotations) it is one narrow service with its own key handling, not a loop.

### 6.2 Session model

```
AgentSession {
  id: sess-<ulid>, workspace: ws-…, backend: Acp{adapter, version}|Terminal{session_id},
  harness: "claude-code"|"codex"|"opencode"|"dsh"|"custom", cwd, policy: ReadOnly|WorkspaceWrite|Full,
  sandbox: Staged{copy_id}|None, state: Starting|Idle|Prompting|Halted|Exited|Closed,
  created_at, last_activity_at, turn: Option<{id, started_at, stop_reason}>,
  queue: Queue, meta: SessionMeta
}
```

- State machine: `starting → idle → prompting → (idle | halted) → exited | closed`, one worker per
  session, one turn at a time, 30-minute turn clock, cancellation is a pre-cancel check plus cancel
  request, and `stop_reason` is normalised from the adapter's vocabulary (never invented). This is the
  old machine, which passed 44 integration tests `[PAIR docs/rust-engine.md]`.
- **Supervisor**: 1 s tick; reaps idle sessions (configurable), reaps dead adapters (marks `exited`
  with the process exit), and never restarts an adapter silently — a restart is a user action or a
  policy (`restart on crash, once, then halt`).
- **Persistence**: `meta.json`-equivalent row in SQLite plus an append-only `events.jsonl` per session
  under the workspace's `agent-sessions/<id>/`. Events are the transcript; rows are the index. A
  bounded in-memory ring (2,000 events / 64 KiB per event) serves live subscribers and emits
  `dropped`/`gap` when a client falls behind — the old ring contract, kept because it is what makes
  "the transcript is incomplete" honest rather than silent.
- **Resume** has two honest modes: `loadSession` (adapter rehydrates; the engine replays nothing) and
  `replay` (a fresh adapter process with the recorded prompts re-sent; tool calls re-run and
  approvals still apply). The UI must say which one it used. `409 load_unsupported` with
  `modes:["replay"]` is the previous behaviour and is correct.
- **Attribution**: per-turn git snapshot (commit/tree + dirty set digest) recorded at turn start and
  end; changed paths that appear during a turn are *linked* to the session as a heuristic (`agent_session`
  on review rows) and labelled as a hint, never as proof — the agent runs as the user
  `[PAIR docs/agents.md §What remains]`.

### 6.3 Prompt queue and outbox (ported)

The queue is engine state keyed by session id, so it works for every ACP backend with no client cache.
Model: items `{id, text, request_id, state: queued|sending|sent|failed, attempts, error, created_at}`,
cap **50** unsent (settled `sent` pruned first), prompt length **32,000** chars queued / 100,000 direct,
FIFO drain on turn end, `sending` is one attempt, a failure settles `failed` and **halts** the drain
(retry resumes; there is no invisible retry loop), cancel halts without clearing, edit/reorder/remove/
restore/clear, idempotency by `request_id`, and backoff on repeated retries (1,2,4…30 s)
`[PAIR docs/agents.md §Prompt queue and outbox]`. Adapted from opencode-rune's inbox queue (MIT,
`features/inbox/src/queue/*`, commit `301cf1b`), attribution header retained.

Two rebuild improvements: the queue lives in its **own table** (not inside `meta.json`) so a reader can
query it without parsing a session blob, and the drain writes a `queue.sent`/`queue.failed` event with
the new turn id so the UI never merges state locally.

### 6.4 Permissions, policy and containment

- Three policies (`read-only`, `workspace-write`, `full`) gate the engine's permission answers and
  map to the harness's own documented flags on a terminal launch. The **19-case permission matrix**
  (3 policies × request categories, pending answers, `allow_always`) is ported as tests
  `[PAIR docs/rust-engine.md §ACP session engine]`.
- The `fs/*` gate is the only genuinely enforced write boundary for ACP: absolute → normalise →
  realpath inside the session cwd; refuse VCS internals; refuse credential-shaped filenames and
  content; binary/1 MiB caps; atomic write preserving mode. Kept, because it is tested and it is the
  boundary the adapter honours `[PAIR docs/rust-engine.md]`.
- Sandbox: **staged copy** (workspace-write sessions run in a private copy, writes confined to it,
  apply/discard explicit) plus OS limits. On Windows the AppContainer helper (`rappct`/`win32job`/
  `windows` `[PAIR docs/ecosystem-adoptions.md §2.1]`) is the intended backend so **network can
  actually be denied**; the previous backend could not deny network and said so. On macOS the honest
  position is: staged copy + `fs/*` + no kernel jail until a `sandbox-exec`/App-Sandbox story is
  validated; the UI must state which tier is active, per session.
- Approvals are records bound to action parameters (policy hash + nonce), not prose; a missing answerer
  is `unavailable`, never a grant — the fail-closed rule from DSH's approval model is the right one and
  is adopted as design `[PAIR docs/competitor-dsh.md §1]`.

### 6.5 Annotations

Comments pinned to `(workspace, target: diff-hunk | file-range | terminal-range, anchor)` with a body
and `resolved` flag; anchors are `{path, content_hash, context_before/after}` so they survive line
shifts and are re-resolved on open; **one** "send notes to agent" action batches all unresolved
annotations into a single prompt (which is then a queue item, so it inherits delivery states and a
receipt). Model adapted from opencode-rune `features/annotations` and Orca's review flow
`[PAIR docs/opencode-rune-generalization.md, docs/orca-terminal-research.md §7.4]`.

### 6.6 Multi-backend registry

A first-class `harnesses.json` (user + defaults) rather than a hard-coded preset table:

```
{ id: "claude-code", kind: "acp", command: [<resolved path>], acp: {adapter: "claude-code-acp",
  npm_pin: "0.16.2"}, detect: ["claude", "--version"], capabilities: {loadSession, mcpConfig: ".mcp.json",
  mcpFlag: "--mcp-config"}, install: {hint, npx?}, docs: "…" }
```

Detection probes `argv[0]` then `<cli> --version` with a **3 s cap**, cached 60 s, and reports
`detected:false` rows (so the UI can show what is missing) plus `version_timeout` with **no** guessed
version — the previous contract, which is unusually honest and worth keeping
`[PAIR docs/agents.md §Presets and detection]`. Capability flags drive the UI: a backend without
`loadSession` offers Replay; one without MCP config support offers the snippet; a terminal-only CLI
offers Relaunch (never an invented resume flag).

### 6.7 MCP surface

**A7 — dual-era MCP, one tool vocabulary, explicit refusals.**

- **Transports**: stdio (`codedon-mcp`, spawned by agents) and Streamable HTTP on the engine
  (`/v1/mcp`), sharing one implementation.
- **Eras**: modern `2026-07-28` (stateless, per-request `_meta` with protocol version and client
  capabilities, `server/discover`, `resultType:"complete"`, `ttlMs`/`cacheScope` on cacheable
  operations, `-32022` for an unsupported version) **and** legacy `initialize` (2025-era) from the same
  process. The previous repository implemented and tested exactly this dual era
  `[PAIR docs/mcp-server.md §Protocol: dual-era]`; the rebuild keeps it because agent clients are
  split across eras and a server that only speaks the new one silently breaks older agents.
- **Tools** (namespaced, ~25): `workspace_*` (list/get/register), `files_*` (list/read/search/replace
  dry-run), `git_*` (status/diff/stage/commit — argv only), `terminal_*` (list/read/send/wait),
  `agents_*` (sessions list/prompt/cancel/queue), `receipt_*` (new/collect/verify/export/list),
  `computer_*` (§8, gated), `library_*` in a library build.
- **Resources**: workspace files (by id), receipts, session transcripts, settings schema, doctor.
- **Refusals are part of the surface**: `tasks/get|update|cancel`, `resources/subscribe`,
  `subscriptions/listen` are `-32601` with a reason, never a fabricated result — the previous server's
  behaviour, kept `[PAIR docs/mcp-server.md]`.
- **Roots and consent**: an MCP client's `roots` are advisory; codedon only serves workspaces the user
  registered, and every mutating tool requires the same policy the UI requires (an agent cannot widen
  its own privilege through MCP).

### 6.8 Agent ADRs

**A3 queue in the engine.** *Rejected:* client-side queue; "busy → 409" without queueing.
*Falsifier:* if delivery-state complexity produces user confusion in usability testing, reduce to
`queued|sending|failed` visible states and keep the rest as engine detail.

**A4 subagents only when reported.** *Chosen:* show child activity only when a backend reports child
sessions/tool calls; otherwise show nothing. *Rejected:* inferring subagents from tool names (a lie the
UI would have to defend). *Falsifier:* if every major harness reports children differently, normalise
behind one `ChildActivity` enum in `codedon-model` — still no inference.

**A6 receipts derived.** *Chosen:* turns produce *evidence drafts*; the receipt engine derives verdicts
(§8.6). *Rejected:* agents authoring verdicts; a numeric confidence field (there is none — deliberately,
`[PAIR docs/receipt-design.md §Verdict model rule 9]`). *Falsifier:* a receipt format adopted by other
tools that requires a probability field — then it is an export-only field, never an input.

**A8 registry, not presets.** *Falsifier:* if user-supplied harness entries become a support burden,
ship signed defaults and keep user entries additive with a "custom" badge.

---

## 7. Computer use

### 7.1 What computer use is for in this product

Three jobs, in priority order: (1) **verify the app the agent just built** (launch it, drive it, observe
it, record a receipt); (2) QA a build in a real window; (3) drive a third-party app when a task
requires it. The previous research separates the layers correctly: codedon already has the *agent*
(ACP/terminal), what it lacks is the **driver** and the **verification loop**
`[PAIR docs/computer-use-research.md §The layers people conflate]`. So the architecture is a driver
behind a contract, with receipts — not an agent.

### 7.2 Tool contract (contract first)

`codedon-computer` defines the verbs every driver must implement; the driver is replaceable.

| tool | effect | side effects |
| --- | --- | --- |
| `computer_status` | driver identity, platform capabilities, permission state (TCC/Accessibility/Screen Recording), tier limits | none |
| `computer_list_apps` / `computer_list_windows` | running apps, windows with ids, bounds, title, focus state | none |
| `computer_observe {window, include}` | AX/UIA tree (compact, diffable text), screenshot, focused element, value reads | none (a screenshot may capture sensitive data — retention TTL) |
| `computer_find {window, query}` | resolve a target element by role/name/value/path | none |
| `computer_wait {condition, timeout}` | element appears/disappears, value equals, window appears, idle (bounded, unsatisfied → non-zero) | none |
| `computer_act {target, action}` | semantic actions: press/invoke, set-value, toggle, select, scroll-into-view, expand | app state |
| `computer_type {target?, text}` / `computer_key {chord}` | text entry into a focused/targeted element; named keys | app state |
| `computer_launch {app, path, args}` | launch an app or file | process |
| `computer_receipt {session}` | the evidence bundle for a session (§7.4) | none |

Every call returns a **receipt-shaped record**, never `{ok:true}`:

```json
{"driver":"native-uia/0.1","app":"notepad","window":"0x…","action":"invoke",
 "snapshot_before":"sha256:…","snapshot_after":"sha256:…","chain_sha256":"…",
 "tree_diff":[{"op":"value_changed","path":"…","before":"…","after":"…"}],
 "action_sent":true,"effect_verified":true,"foreground_changed":false,
 "user_active":false,"duration_ms":42,"limitations":[]}
```

`effect_verified` is only true when a **post-state read** proves the change (a tree diff, a value
read, a window/appearance change). "The call returned" is not an effect — that is rule 2 of the
computer-use research and the entire point of the receipt bridge.

### 7.3 Driver plan: native Rust, permissive, no script runtime

**Decision: build the native driver.** Windows first (the author's platform and the most complete
accessibility API), macOS second but designed for from the first commit.

| platform | observation | semantic action | input | screenshot |
| --- | --- | --- | --- | --- |
| Windows | UI Automation tree (`windows` crate, `IUIAutomation`, tree walker, cached properties, text pattern) | UIA patterns (`Invoke`, `Value`, `Toggle`, `SelectionItem`, `ExpandCollapse`, `ScrollItem`) — no focus steal | `SendInput` only when semantic action is impossible; `PostMessage` typing for background targets | `Windows.Graphics.Capture` (per-window, no screen recording prompt) |
| macOS | Accessibility API (`AXUIElement`, `objc2` + ApplicationServices), window list via CGWindowList, **ScreenCaptureKit** for window captures | `AXPress`, `AXValue` set, `AXSelectedRows` etc. | `CGEvent` (with a user-idle check), no AppleScript | ScreenCaptureKit (requires Screen Recording TCC) |

Rejected bases, with the exact reasons:

- **Orca's `computer-use-windows` PowerShell runtime (MIT).** The previous implementation adapted it
  `[PAIR tools/computer/Cargo.toml header]` and it was **rejected as a shippable base after an
  AMSI/Defender false positive**. Independently: shipping a 142 KB PowerShell driver that constructs
  arbitrary UIA calls is a large untyped attack surface, it is slow to start, and it fails on
  ConstrainedLanguage/AppLocker machines. Not shippable for a signed desktop app.
- **Cua Driver (MIT Driver, AGPL-3.0 `cua-perception`, FSL `cua-spaces`).** The research already
  gated it on an audit: *ship the MIT Driver only, never the perception extension or Spaces*
  `[PAIR docs/computer-use-research.md §Licence rule]`. In the rebuild it is **not selected**: the
  advertisement-vs-repo split means the licence gate must prove absence in the *published artifact and
  installer*, which cannot be discharged at design time, and adopting a whole product's driver for a
  panel gesture is a heavier dependency than 6–8k lines of Rust we control. It stays a **candidate
  for a driver swap** behind the same contract, and its feature list (background delivery, MCP, SDK,
  TCC guidance) is the conformance checklist.
- **dsh-cua (MIT, Python, 19 MCP tools).** The best Windows *human-coexistence* design — cross-agent
  mutex, `user-active` yield, `effect_verified` receipts `[PAIR docs/computer-use-research.md §GitHub]`
  — and it is kept as a **conformance reference** for behaviour (and an optional external MCP server
  a user may point codedon at), not as the shipped driver: it is a Python process, and it is
  Windows-only.
- **OmniParser / UI-TARS.** AGPL-layer history and model-weight terms respectively; vision grounding
  is a *fallback path inside the agent*, not a component of the product. If a vision fallback ships,
  it is a model call the agent already has, or an optional local model the user installs.

### 7.4 Receipts and the verification loop

- Every computer-use session is an evidence trail: observations (screenshot + tree snapshots with
  SHA-256), actions (with the target id and the pre/post snapshot), and a verdict of
  `effect_verified` per action.
- `computer_receipt` exports the session as receipt evidence (`kind:"computer_use"`, producer role
  `verifier`) that the receipt engine consumes like any other evidence. A UI claim like "the app
  launches and the Save dialog accepts text" is then *derived* from the trail.
- The "verify the app" loop is a **scenario**: observe → act → observe → diff → receipt; when the tree
  is ambiguous, the loop **stops and asks** (the research's finding: long-horizon failures are mostly
  constraints and skipped verification, not click grounding `[PAIR docs/computer-use-research.md §arXiv]`).

### 7.5 Safety tiers

| tier | verbs | rule |
| --- | --- | --- |
| T0 read | status, list, observe, find, wait, receipt | always allowed; screenshots carry a retention TTL and are excluded from any upload by default |
| T1 semantic | `computer_act`, `computer_type` into an element | allowed with a visible action log; **serialised per app** via a cross-process mutex (two agents must not fight); refused if the app is the IDE itself unless explicitly targeted |
| T2 keyboard | `computer_key` chords | opt-in per app; block quit/lock/shutdown/logout/sleep and destructive chords by allow-list; refuse while the user is active (idle < 1.5 s) |
| T3 raw | coordinate clicks, drags, scroll at a point | opt-in per session, explicit warning, never default, always logged |

Cross-cutting: a per-app allowlist (default: nothing enabled, read-only for any app); no secrets in
prompts or logs (the driver redacts value reads of secure/password elements — `IsPassword` on Windows,
`AXSecureTextField` on macOS); the action log is append-only per session; `user_active` is reported on
every action and the driver yields (refuses) rather than fighting the cursor.

### 7.6 macOS TCC and embedding

This is the part that fails if planned late.

- The driver ships as a **signed helper inside the app bundle** (`Contents/Helpers/codedon-computerd`),
  same Team ID, hardened runtime, signed *inside-out* as part of the app's signing (helper first, then
  app), and notarized with the app. A bare unsigned daemon cannot hold Accessibility or Screen
  Recording grants.
- The `Info.plist` declares the usage strings (`NSAppleEventsUsageDescription`,
  `NSAccessibilityUsageDescription`-class keys as applicable) and the app requests Accessibility and
  Screen Recording **once, with an onboarding panel that explains what each grant enables and links to
  System Settings**; the driver reports the grant state (`granted|denied|not_determined`) and the
  tools refuse with a stable code (`tcc_denied:accessibility`) rather than failing mysteriously.
- Grants survive updates when the signing identity and bundle id are stable; this is a **release-
  blocking test on real hardware** (§9.5, §10 V5), not an assumption. Background delivery, off-Space windows
  and minimized windows are explicit test cases `[PAIR docs/computer-use-research.md §integration plan step 6]`.
- The driver is launched by the engine, but its TCC identity is the helper's — so a re-install into a
  different path must not invalidate grants; the helper path is inside the app bundle, which is the
  stable, signed location.

### 7.7 Computer-use ADRs

**C1 contract before driver.** *Rejected:* adopt a driver first and shape tools to it (locks the
product to one vendor's verbs and receipts). *Falsifier:* if the native driver cannot achieve
background delivery on Windows (UIA patterns failing on Chromium/Electron targets), the contract is
unchanged and the driver gains a *targeted* PostMessage path — verified by receipts, labelled in
`limitations`.

**C2 native driver over Cua.** *Falsifier:* the native driver's tree coverage is materially worse than
Cua's on a 20-app test set *and* a licence+packaging audit proves the Cua artifact is permissive in the
shipped tree. Then Cua becomes the macOS/Linux driver behind the contract, and the native driver the
fallback.

**C3 no script runtime in the shipped driver.** *Falsifier:* none — this is a security rule, not a
preference.

**C5 signed embedded helper.** *Falsifier:* measured TCC instability across updates with an embedded
helper → then the driver ships as a separately signed app the user installs once (worse onboarding,
stable grants), and the product says so.

---

## 8. Storage and configuration

### 8.1 Files on disk

```
<data-dir>/                                  # B7: <app_local_data_dir>/data = %LOCALAPPDATA%\dev.codedon.desktop\data (Win), ~/Library/Application Support/dev.codedon.desktop/data (mac)
  codedon.db                                 # SQLite: metadata, workspaces, settings cache, jobs, sessions index, queue
  engine.json  engine.token  engine.lock  engine.log   # discovery, bearer token (0600), single-instance, log
  clean-shutdown                             # marker: the last exit was clean (absent after a crash)
  settings.json                              # user settings (JSONC, schema-validated)
  keymap.json                                # user keymap overrides
  sessions/<id>/events.jsonl                 # append-only transcript per agent session
  receipts/<id>.json + receipts/index.jsonl  # receipts: files (exportable) + append-only event index
  drafts/<workspace-id>/<buffer-id>.draft     # crash-draft journal (CDR2, typed text, unsaved)
  backups/pre-v<N>-to-v<M>-<utc>.db          # VACUUM INTO snapshots before a migration (newest 2)
  crashes/                                   # dumps + metadata + support bundles
  logs/jobs/<job-id>.log                     # capped job logs
  terminald/                                 # terminald's own state (pid/token/socket)
<workspace>/.codedon/
  workspace.json                             # {schema, id, name, created_at, trusted_at}: the folder's own marker
  index/code.db                              # FTS5 index — disposable, rebuildable
  agent-sessions/, annotations.jsonl, review/
```

**Phase B7 layout (implemented).** The mutable root is Tauri's identifier-named
`app_local_data_dir()` — `%LOCALAPPDATA%\dev.codedon.desktop` on Windows,
`~/Library/Application Support/dev.codedon.desktop` on macOS — with the engine's `--data-dir` at
`<root>/data` (the tree above) and the daemon at `<root>/terminald`. Versioned staged executables live in
`<root>/runtime/<sha8>/`, the MCP server at the stable `<root>/bin/codedon-mcp[.exe]`, crash records in
`<root>/crashes/`, downloaded updates in `<root>/update/` and shell runtime state in `<root>/run/`.
**Nothing mutable lives in the install directory** (`$INSTDIR` / the `.app`): the installer replaces that
tree whole, and only the shell itself runs from it. A one-time lossless migration copied the pre-B7
`%LOCALAPPDATA%\codedon` data into this layout.

**Why this shape.** SQLite for anything queryable and transactional; files for anything that must be
readable/exportable without the app (receipts, transcripts, logs) and for anything that is a *deliverable*
(a receipt is an artifact you can attach to a commit). The old engine already split exactly this way:
`studio.db` for rows, `<workspace>/index/code.db` for the FTS5 index, receipt files +
`index.jsonl` `[PAIR docs/rust-engine.md §Security parity, §Verification receipts]`.

`<workspace>/.codedon/workspace.json` is written atomically (best-effort: a read-only folder can still
be registered) and lets a folder keep its workspace id when the data directory is lost; a reinstall
adopts the marker id instead of creating a duplicate, and a marker that names an id already mapped to a
different root is refused (`workspace_exists`), never silently re-pointed. `.codedon/` and the VCS
internals (`.git`, `.hg`, `.svn`, `.bzr`) are filtered from listings and walks *and* refused by the fs
boundary, so "what you can see" and "what you can read" agree. Watcher state is in memory and in
`/v1/health`, never on disk. *(updated by research E29/E37)*

File content identity is **SHA-256** (`sha2` 0.11.3, streaming 128 KiB; measured 1,569 MiB/s, 1 MiB
p50 0.44 ms): `FileDigest` is contractually SHA-256, so blake3's 1.65× measured advantage is rejected
(it is client-visible identity, not an internal optimisation), and xxhash is non-cryptographic and never
used for identity. A truncated read reports `meta.digest = None` — a prefix hash is not a file identity.
Every engine-originated write (and the marker) uses `atomic-write-file` 0.3.1: a same-directory temp →
`sync_all` → rename, so the temp cannot cross a volume by construction and a symlink swapped in after
the containment check is replaced, never followed. Measured: 64 KiB p50 2.18 ms, 1 MiB p50 2.77 ms.
Process kill is safe; power loss may lose the last write, and macOS xattrs/ACLs are not preserved (a
recorded limitation, R5-8). *(updated by research E33)*

### 8.2 SQLite

- `rusqlite` **0.43.0** with `bundled` (MIT; SQLite **3.54.1**, public domain; `libsqlite3-sys`
  0.40.0) — `bundled` is what keeps Windows/macOS from disagreeing about SQLite version, JSON1 and
  FTS5, and it compiles **FTS5, FTS3, JSON1, RTREE, STAT4, column metadata and API armour** in, so
  step 8's index needs no second engine. Gate the feature set on real behaviour (`fts5` table +
  `MATCH`, `json_extract`, `bm25`): `ENABLE_JSON1` is no longer reported as a compile option even
  though JSON is present. *(updated by research E9/E16)*
- Open the writer connection in exactly this order: `busy_timeout=5000` **first**, `journal_mode=WAL`
  (**verify** the readback is `wal`), `synchronous=NORMAL` (raised to `FULL` for a Tier-0 batch and
  restored after), `foreign_keys=ON`, `wal_autocheckpoint=1000`, `journal_size_limit=16777216`,
  `temp_store=MEMORY`, `cache_size=-16000`, `mmap_size=0` (explicit: **no mmap**), `trusted_schema=OFF`,
  `defensive=ON`, and `fullfsync=ON` **on macOS only** (setting it on Windows is a stored no-op, so
  it is compiled out there). `defensive` is write-only (no readback and `writable_schema=ON` was
  accepted under it in the probe), so the gate asserts an observable effect — a write to an FTS5
  shadow table is refused — rather than its value. Reader connections are
  `SQLITE_OPEN_READ_ONLY` + `query_only=ON`. Close with `wal_checkpoint(TRUNCATE)` + `PRAGMA optimize`;
  `doctor` prints `sqlite_version()` and the feature probes. Update policy: pinned exact;
  monthly/advisory check; never ship a bundled SQLite older than the WAL-reset fix (3.51.3/3.53.0).
  *(updated by research E9/E16)*
- **Write-behind**: a dedicated writer **std thread** owns the single `Connection`; async producers
  submit `Batch { kind, ops, ack }` over a bounded `tokio::sync::mpsc` (1024) and await `oneshot`
  acks. Coalescing is a keyed dirty map **on the async side** (`(table, primary key)`, last write
  wins; state 250 ms, documents 500 ms, one tick drains the due entries into one batch). Tier-0 work
  (`agent_queue_items`, receipt seal, `audit_log`) commits immediately with `synchronous=FULL`
  switched on for that transaction, and the ack means durable — the opencode-storage rule
  "Tier-0 work commits before callbacks" holds on one connection `[PAIR docs/opencode-rune-adoption.md §3]`.
  Backpressure: coalesced kinds never block the caller (the batch stays in the dirty map and is
  retried on the next tick; the map is capped at 10,000 keys and forces a flush beyond it), Tier-0
  waits with a 2 s deadline and is never silently dropped. A writer error flips storage to
  `Degraded` (Tier-0 refused, pending acks failed) and the thread stays alive to serve
  `flush`/`checkpoint`/`close`. Reads use read-only connections (`query_only=ON`) via
  `spawn_blocking` + a `Semaphore`, never the writer's connection; no `Mutex<Connection>` exists.
  Measured (research probe): 2,000 rows through the channel in 16.2 ms, batching 31× faster than
  autocommit, Tier-0 p50 1.2 ms / p95 2.1 ms; the scaffold step-4 gate re-measured the same shape
  on this host at 15.6 ms for 2,000 rows and Tier-0 p50 1.53 ms / p95 2.40 ms.
  *(updated by research E19)*
- **Migrations: hand-rolled.** `migrations/NNNN_<name>.sql`, `include_str!`-embedded, applied one
  `BEGIN IMMEDIATE` transaction each, recorded in
  `schema_migrations(version, name, checksum, applied_at, duration_ms, binary)`; `PRAGMA user_version`
  is kept in sync in the same transaction for cheap checks. The checksum is SHA-256 over the
  **CRLF-normalised** migration bytes (`.gitattributes` pins `*.sql text eol=lf`), so a Windows/macOS
  checkout cannot produce a false `db_migration_modified`. Rules: forward-only, no data loss in a
  migration, a failed migration rolls back and the engine refuses to start (better than a
  half-migrated DB); opening a DB whose `user_version` **or** `MAX(version)` is **newer** than the
  binary refuses with `db_from_newer_version` and advises updating; each migration commits with its
  ledger row and `user_version` together, and `PRAGMA foreign_key_check` must be clean before the
  commit. Before any pending migration, `VACUUM INTO backups/pre-v<N>-to-v<M>-<utc>.db` is taken and
  verified (open read-only with `?immutable=1`, `PRAGMA quick_check`); the newest **2** are kept.
  Every migration has a fixture test that opens a previous-version database and asserts the result
  rows. Rejected: `rusqlite_migration` 2.9.0 / `refinery` 0.10.0. **The licence question is closed**
  (Apache-2.0 and MIT respectively, both allowed); the reason is control: content checksums (an edited
  *already-applied* migration must refuse to start), refuse-newer semantics, the pre-migration
  snapshot, and a fixture per migration — ~200 lines we want to read and test.
  *(updated by research E10/E17)*
- **Tables (initial):** `schema_migrations`, `workspaces`, `workspace_trust`, `recent_files`,
  `settings_kv` (cache only), `jobs`, `job_logs_meta`, `agent_sessions`, `agent_turns`,
  `agent_queue_items`, `annotations`, `receipts_index`, `terminal_layouts`, `harness_registry`,
  `audit_log` (all `STRICT`, timestamps as Unix ms). *(updated by research E23)*
- **Backups/integrity:** `VACUUM INTO` is the snapshot primitive (one statement, sidecar-free, no
  second feature); the `rusqlite` backup API is kept only for a future restore-in-place. Pre-migration
  snapshots keep the newest 2; a user export is `VACUUM INTO` to a chosen path; a restore is a CLI
  operation with the engine stopped and a pre-restore copy. On startup, `PRAGMA quick_check` runs
  **only when the previous shutdown was unclean** (the clean-shutdown marker was absent); full
  `integrity_check` runs on demand/`doctor`, never on every launch. *(updated by research E22)*
- **Network filesystems**: WAL is unsafe on some network shares and sync folders. On open, detect the
  volume type (Windows: `GetDriveType`; macOS: `statfs` f_mntfromname / ignore lists) and refuse or
  warn with a documented "local disk required" message. This is a real support issue for Windows users
  with redirected AppData; a UNC data dir is refused with `data_dir_not_local` **before** the lock or
  the database is touched. Step 4 implements the path-provable half (UNC) and leaves full drive-type
  detection to `codedon-platform`; the verified `journal_mode=WAL` readback is the second net.
  *(updated by research E16)*

### 8.3 Settings

- **Layered**: defaults (compiled) < user (`settings.json`) < workspace (`.codedon/workspace.json`) <
  session overrides (ephemeral). Resolution is a pure function in `codedon-config` with a `provenance`
  map ("this value came from workspace settings") that the settings UI shows — the honesty feature that
  makes settings debuggable.
- **JSONC** for user settings (comments and trailing commas tolerated; the previous repo parsed Zed's
  JSONC and kept server order `[PAIR docs/rust-engine.md §Language server routes]` and users expect
  comments in a settings file). A published **JSON Schema** validates on load; an invalid file is
  reported key-by-key, never silently dropped, and the engine keeps running on defaults with a banner.
- **Keymap**: resolution is a pure function (context → binding → command), with conflict detection at
  load and a "which command will this key run here?" inspection command — because a configurable
  keymap with silent conflicts is a support burden.

### 8.4 Secrets

- `keyring` 4.2.0 (`MIT OR Apache-2.0` `[VERIFIED crates.io API 2026-12-02]`) → Windows Credential
  Manager, macOS Keychain, under service `dev.codedon` and an account name derived from
  `(workspace?, provider, key-name)`.
- A `SecretRef { service, account }` type in `codedon-config`; only `codedon-platform` can resolve it,
  and the resolved value never enters a serialised struct (`SecretRef` has no `Serialize`, and the
  redaction layer refuses to format `SecretString`).
- **Never**: in SQLite, in `settings.json`, in argv, in logs, in receipts, in crash dumps (the dump
  writer excludes nothing by default — so the *policy* is: no secret is ever held in long-lived memory
  beyond a call, and the support bundle is built from an explicit file list, not from a memory dump).
- Migrating from a plaintext config: none exists — the previous product had no secret store, so there
  is no migration debt. Environment-variable fallbacks (`CODEDON_*`) exist for CI/tests only and are
  documented as such.
- **Workspace secret classification is a small first-party classifier, not a scanner crate**
  (`codedon-core::secret`): a pure `&str` path + `&[u8]` content → `None | Filename(class) |
  Content(rule_id)`, with stable rule ids (`env_file`, `private_key`, `cloud_credential`,
  `package_registry`, `vcs_credential`, `password_store`, `pem_private_key`, `aws_access_key_id`,
  `github_token`, `jwt`, `high_entropy_assignment`, …). The policy matrix is the security boundary:
  **user reads/writes are never blocked** by a content heuristic (the entry is flagged
  `FileMeta.sensitive`); the agent fs gate (step 10) refuses with a typed `file_secret_refused` carrying
  the rule id; listings flag; index/search exclude; logs carry the rule id, never the value; allowlists
  are explicit and audited; a false-positive corpus with per-rule budgets pins the promise. There is no
  scanner crate (`secretshape` is a watch-list entry until 1.0). *(updated by research E34)*

### 8.5 Session logs

- `events.jsonl` per agent session: append-only, one JSON object per line, `{seq, at, type, payload}`,
  fsync'd on turn boundaries, rotated at 64 MiB with a numbered sibling (`events.1.jsonl`).
- The row index (`agent_turns`, `agent_sessions`) is derived and rebuildable from the JSONL — that is
  the crash-recovery story: a torn final line is discarded, everything before it is truth.
- Terminal transcripts are files written on demand (§5.3), never a DB blob.

### 8.6 Receipts

Receipts are the product's verification artifact, and the previous repository's design is unusually
complete — it is **ported, not redesigned**:

- `receipt/1` schema (subject/materials, claim with `does`/`does_not`/`truth_condition`, evidence with
  argv + exit + stdout/stderr hashes, baseline, provenance incl. model config hash + approvals bound to
  action parameters, verdict, limitations, signing, links) `[PAIR docs/receipt-design.md §Schema]`.
- Five derived verdicts (`verified|partial|unverified|contradicted|unassessable`), **derived, never
  authored**; nine rules including "prose is never evidence", "admissibility precedes status",
  "contradiction dominates", "coverage ceilings", "independence floor", "≥3 agreeing runs for
  stochastic checks", closed reason-code vocabulary, "waivers never promote", and **no probability
  field** `[PAIR docs/receipt-design.md §Verdict model]`.
- **Fail-closed cases implemented as tests** (8): edited test files → `unassessable/TEST_FILES_EDITED`;
  artefact mismatch; two admissible conflicting runs → `contradicted`; self-attested only → `partial`;
  skips added → `unassessable/SUITE_SKIPS_ADDED`; prose only → `unverified`; baseline absent; tool
  unavailable `[PAIR docs/receipt-design.md §Acceptance tests]`.
- Storage: file per receipt + append-only `index.jsonl` of events (`created|collect|sealed|verified|
  exported|deleted`), sealed on first verify (a re-run issues a **new** receipt), 8 MiB cap, atomic
  temp+rename.
- Signing: v0 `unsigned` is valid and honest; v1 optional DSSE over the receipt with the user's SSH/git
  key; export in-toto Statement v1 + DSSE shell. Never emit SLSA `PASSED` unless `state == verified`.
- CLI exit codes (0 verified, 1 contradicted, 2 unverifiable, 3 malformed) — kept, because scripts and
  CI depend on exit codes, not prose.

### 8.7 Storage ADRs

**S1 SQLite + hand-rolled migrations.** *Falsifier:* migrations become complex enough (data
transformations with rollback needs) that a migration framework earns its place — the schema stays,
the runner is swapped.

**S2 files for artifacts, DB for indexes.** *Rejected:* everything in SQLite (receipts would stop being
portable artifacts; transcripts would need a reader). *Falsifier:* a receipt that genuinely needs
relational queries beyond `index.jsonl` — then a projection table is added, the files remain truth.

**S3 keyring.** *Rejected:* encrypted store + local key (theatre); plaintext config (unacceptable).
*Falsifier:* a headless CI/daemon mode where no keychain exists — then a documented "no keychain:
secrets unavailable" state with an explicit opt-in file mode for automation, never a silent fallback.

**S4 crash-draft journal.** *Chosen:* one small **per-buffer** draft file, `CDR2`, written
temp→`fsync`→rename (`atomic-write-file`) on an edit-idle debounce (500 ms) plus on hide/quit — so
a kill loses at most one debounce interval. Format v1: magic `CDR2` | u16 version=1 | u16 flags |
u32 header_len + u32 header_crc32 | UTF-8 JSON header (buffer id, workspace id, relative path, base
mtime/size, saved SHA-256 prefix, written_at) | u32 text_len + u32 text_crc32 | the typed text
verbatim. Two CRCs make a torn header distinguishable from a torn payload; on any mismatch the
**whole record is discarded**, never a partial restore, and a torn tail keeps the last complete
record (also what recovery's truncate repairs). Path
`<data-dir>/drafts/<workspace-id>/<buffer-id>.draft`, where the buffer id is a stable
`codedon-model` id (a rename does not orphan a draft). **Not mmap'd** (the earlier wording in this
document): `memmap2` needs `unsafe`, which `[workspace.lints] unsafe_code = "forbid"` forbids in
`codedon-storage`, and a kilobyte-to-megabyte draft gains nothing from mmap while adding a SIGBUS
failure mode on truncation. Not a JSON envelope (the payload is already UTF-8; escaping doubles the
copy and turns a torn write into "invalid JSON" instead of a CRC mismatch) and not an append-only
delta log in v1 (typed text is bounded; recovery is "verify one file"; the record sequence format
is forward-compatible with deltas). Caps: payload ≤ 4 MiB (covers the 1 MiB editable cap after
UTF-8 expansion; over that the journal is skipped with `draft_skipped_oversize`, never truncated),
drafts directory ≤ 64 MiB (oldest pruned), retention 14 days. Recovery prompts only when the
previous shutdown was unclean (clean-shutdown marker absent) or the buffer was active; a clean
shutdown never prompts, which is S4's own falsifier. Privacy: typed text may contain a pasted
secret, so drafts live in the per-user data dir, are never logged and are excluded from support
bundles; a log line carries the buffer id only. "Process-kill safe; a power loss may lose the last
draft write" is documented honestly. *Rejected:* relying on SQLite write-behind alone (a kill
between coalesced writes loses typed text). *Falsifier:* if the journal produces false "recovered"
prompts, prefer the DB version and make the journal opt-in; if a 1 MiB draft write p95 exceeds
~10 ms on macOS, move to deltas. *(updated by research E11/E18)*

---

## 9. Platform services

### 9.1 The rule **(reconciled with the UI decision)**

**Platform features that the user interacts with are implemented natively, not by shelling out to
PowerShell/osascript.** The AMSI/Defender incident on the Orca PowerShell driver is the concrete
reason: a shipped `.ps1` can be flagged by endpoint protection, and a false positive on a driver is a
product incident. Shelling out is allowed only for **revealing** (`explorer`, `open`) and for **user-
visible tools the user already owns** (`git`, `cargo`), never for notifications, menus, dialogs,
clipboard, deep links or updates.

**All OS access lives in `apps/codedon/src-tauri`**, through Tauri 2's native APIs and the official
plugins (all MIT/Apache-2.0 `[UNVERIFIED — each plugin verified at scaffold step 12]`). The webview is
a sandbox with no OS capability, a strict CSP (no remote content, no inline script, no `eval`) and a
closed command allowlist. This is the security benefit of the UI decision, and it is why the engine
token never has to be in JS (§2.3).

### 9.2 Windows (shell + plugins)

| service | implementation |
| --- | --- |
| window / menus | Tauri 2 native menu API driven by **one role-based menu model** (`about`, `preferences`, `quit`, `hide`, `zoom`, `copy`, `paste`, `undo`, `redo`, …) rendered by the shell; Windows gets the window-menu placement, macOS the app menu (§9.3) from the same model |
| file dialogs | `tauri-plugin-dialog` (native `IFileDialog`), async, never blocks the UI thread |
| clipboard | `tauri-plugin-clipboard-manager`; file-copy via `windows` crate `CF_HDROP`; image paste |
| drag & drop | Tauri's built-in drag-drop events (OS files onto the window) + internal DnD; a drop onto a folder in the tree moves/copies with an explicit confirm |
| notifications | `tauri-plugin-notification` → **Windows toast** via WinRT `ToastNotification`; no tray balloon pretending to be a notification |
| single instance | `tauri-plugin-single-instance` (named mutex) + argv/URL forwarding to the running instance |
| deep links / file associations | `tauri-plugin-deep-link`: `codedon://` under `HKCU\Software\Classes`, per-extension associations written **per-user**, with an in-app toggle and a truthful note that Windows lets the user override them |
| reveal / open | `tauri-plugin-opener` (`explorer /select,`) |
| autostart | `tauri-plugin-autostart` (per-user `Run` key), off by default |
| TCC-equivalent permissions | none on Windows beyond UAC (never requested) and the notification toggle |
| update | `tauri-plugin-updater` (§9.5) |
| crash reporting | §9.6 |

### 9.3 macOS (shell + plugins)

| service | implementation |
| --- | --- |
| window / menus | the app menu bar from the same role-based model; `NSApplication` roles (Services, Hide, Quit) must exist or the app feels foreign |
| file dialogs | `tauri-plugin-dialog` (native `NSOpenPanel`/`NSSavePanel`), sheet-attached to the window |
| clipboard | `tauri-plugin-clipboard-manager` + `NSPasteboard` file URLs |
| drag & drop | Tauri drag-drop events + `NSDraggingDestination` for OS drops |
| notifications | `tauri-plugin-notification` → `UNUserNotificationCenter`, with an explicit first-use permission prompt and a "notifications are off" state |
| single instance | `tauri-plugin-single-instance` + distributed notification for argv/URL forwarding |
| deep links / file open | `tauri-plugin-deep-link` (`CFBundleURLTypes` in `Info.plist`) + `application:openURLs:` / `application:openFile:` |
| reveal | `open -R` (the OS verb; allowed shell-out) |
| autostart | `tauri-plugin-autostart` → login item, visible in Login Items |
| TCC | Accessibility + Screen Recording for the **computer-use helper** only (§7.6); the app itself needs neither |
| update | `tauri-plugin-updater` (§9.5) |
| crash reporting | §9.6 |

### 9.4 The webview has no OS capability

`apps/codedon/src` contains **zero** OS calls and zero product rules: it calls typed commands and
renders results. `src-tauri` is the only OS-facing Rust, and it exposes an explicit command allowlist
(`fs_*` through the engine — not directly; `terminal_*`; `dialog_*`; `clipboard_*`; `notification_*`;
`window_*`; `app_*`). `src-tauri` also contains no domain logic beyond the engine client and OS
adapters; the domain is in the crates (§3.1). Enforced review-wise by the crate graph rule (W1/rule 6)
and technically by a lint/CI check that `src/lib/**` imports no Tauri or DOM-OS API.

### 9.5 Signing, notarization, packaging, updates

**Packaging.**

| platform | artifact | notes |
| --- | --- | --- |
| Windows | **NSIS per-user installer** (primary, no elevation, the format `tauri-plugin-updater` installs natively) plus a **per-machine WiX MSI** as the enterprise/Intune secondary (Tauri's MSI template is machine-wide; it is not the default install) | the previous repo proved a per-user WiX 5 MSI (41.9 MiB, 5,080 payload files) `[PAIR docs/installer.md]`; with Tauri the lowest-risk primary is its own NSIS bundler because the updater installs it without a custom helper. MSI stays as a signed secondary artifact because enterprise deployment asks for it. Not `cargo-dist`'s MSI `[PAIR docs/ecosystem-adoptions.md §2.10]`. Phase B7 ships exactly this shape (`docs/scaffold-phase-b7-evidence.md`) |
| macOS | universal `.app` (x86_64 + arm64) in a signed **DMG**, plus a zip for the CLI | universal so one download serves both; helper binaries inside the bundle; Tauri's DMG bundler with the standard drag-to-Applications layout |
| CLI | both artifacts carry the signed binaries | the engine and `codedon-mcp` are signed and shipped inside the installer and the `.app` (agents spawn them from paths without a shell `PATH`) |

**Signing (the previous repo's proven matrix is the template** `[PAIR docs/process-playbook.md §4.3]`**).**

| step | Windows | macOS |
| --- | --- | --- |
| identity | Azure Trusted Signing (or an EV/Azure-verified cert), exe signed **before** the MSI, MSI signed after | Developer ID Application, hardened runtime, secure timestamp |
| order | sign binaries → build MSI → sign MSI → checksums → sign checksums | sign helpers → sign frameworks → sign app (inside-out) → notarize → staple → build DMG → sign DMG → notarize+staple DMG |
| proof in the release | `Get-AuthenticodeSignature` = `Valid` on exe+MSI, recorded thumbprint/issuer | `codesign --verify --deep --strict`, `spctl -a -vv`, `stapler validate` on app **and** DMG |
| missing secret | unsigned artifact **plus a `::warning::`**, and the release job **refuses to publish** a signed-required channel | same |
| CI runners | `windows-2025` (+ arm64 runner for an optional build) | `macos-14` (arm64) + `macos-13` (x86_64) or a single universal build with both SDKs |

**Updates.**

- Manifest per channel at a stable URL: `{version, channel, platform, arch, url, sha256, size,
  min_supported_version, notes, published_at}` — the schema `tauri-plugin-updater` expects.
- **Two checks, both required**: the plugin verifies the **minisign signature** over the manifest
  (one key, held in the release environment, rotated with a published key id), and `codedon-platform`
  additionally verifies the **platform signature** of the downloaded artifact —
  `WinVerifyTrust` + the signer's subject/publisher (Windows) or `SecStaticCodeCheckValidity` against
  the expected Team ID + notarization ticket (macOS). The OS check is what actually binds the bits to
  the publisher; SHA-256 alone is integrity, not authenticity. Phase B7 implements this check in
  `codedon-osverify` (the only crate with FFI).
- Staging + install: download to `<data-dir>/update/<version>/`, verify both signatures, then the
  plugin runs the installer (NSIS silent per-user on Windows; the `.app` replacement on macOS), the app
  relaunches. On any failure the downloaded bytes are deleted and the failure is reported with its
  reason; macOS restore-the-previous-bundle is handled inside the plugin, and the feed's `rollout: 0` /
  `min_supported_version` switches are the product-level kill switch. **Downgrades are not supported**
  (`allowDowngrades: false` at both layers); going back is a reinstall from the archived installer, and a
  bad release is a forward fix.
- Channels: `stable` and `nightly` (nightly is opt-in, signs the same way, same verification). No
  silent forced update; a security-critical minimum version can be *required* with an explicit dialog
  that names the reason (a mandatory-update policy is a product decision, and if adopted it is stated,
  not hidden).
- **Restart gating** (§2.4) applies: the update is downloaded and verified but the restart is deferred
  while turns or jobs run, with the reason shown.

### 9.6 Crash reporting

- `crash-handler` 0.8.1 + `minidumper` 0.11.0 (`MIT OR Apache-2.0` `[VERIFIED docs/ecosystem-adoptions.md §2.3]`),
  with a separate monitor process, dumps under `<data-dir>/crashes/`, retention (last 5, ≤ 30 days).
- **Local-first**: a crash is written locally, and a dialog offers *Copy diagnostics* / *Open dump
  folder* / *Save support bundle*. Upload is opt-in and names exactly what leaves the machine.
- A **support bundle** is built from an explicit file list (logs, doctor output, settings with secrets
  redacted, DB schema version, engine/UI versions, recent journal), never from a memory dump; the
  bundle manifest lists every included path and hash, and the UI shows it before upload.
- **Honesty rule**: a minidump is a memory snapshot and can contain tokens, prompts and paths; the
  previous research says so `[PAIR docs/ecosystem-adoptions.md §2.3 redaction hooks]`. Therefore
  automatic dump upload is **off by default** and a dump is never attached to a receipt.
- A crash during an agent turn is recorded in that session's event log as `engine_crashed` with the
  dump id, so a receipt can say the evidence is inadmissible rather than claiming the run completed.

### 9.7 Platform ADRs

**L1 native platform services, in the shell.** *Rejected:* PowerShell/osascript for
notifications/menus/updates (endpoint-protection flags, untyped surface, slow); OS access from the
webview (capability leak). *Falsifier:* a required OS feature with no Tauri plugin or Rust binding —
then a small signed, reviewed helper binary in the bundle, not a script.

**L2 Tauri bundler: per-user NSIS + universal DMG; MSI optional.** *Rejected:* machine-wide install
(needs elevation, fights developer permissions), Homebrew-only (a second-class Windows story), a
hand-built MSI as the *primary* artifact (it costs a custom updater path we then have to maintain;
the previous repo's MSI recipe is kept as the enterprise secondary). *Falsifier:* NSIS proves
unreliable for per-user upgrades in practice, or enterprise demand makes MSI the majority — then the
MSI becomes primary and the updater path is revisited, not the architecture.

**L3 updater: framework manifest signature **and** platform signature.** *Rejected:* trusting the
manifest signature alone (a second trust root no OS validates); trusting SHA-256 alone (integrity only).
*Falsifier:* an update path where the OS cannot verify (Linux later) → that platform keeps the minisign
check and documents the difference.

**L4 local-first crash reporting.** *Falsifier:* support volume makes opt-in upload impractical → a
first-run choice with a clear statement, still never silent.

---

## 10. Testing and verification (keeping an agent-built codebase honest)

The premise of this repository is that agents will write most of it. That makes the *verification
system* part of the architecture, not a chore after it. Eight mechanisms, each with a concrete
artifact:

**V1 — model-first, so the expensive surface is small (in both languages).**
Rust: every rule that matters is a pure crate with no IO — `document` (position mapping, save/conflict
state machine), `receipt` (verdict), `agents` (queue state machine, policy matrix), `terminal` (session
records, paste-guard contract), `config` (layering/keymap merge), `index` (query building), `api`
(types). Those are where property tests, fuzzers and the mutation budget go. TypeScript: the same rule
one level down — `apps/codedon/src/lib/**` is view-models and reducers with **no framework imports**, so
it is Vitest-tested in isolation (the UI decision's seam, which is also what makes the Rune fallback a
re-host rather than a rewrite `[PAIR docs/rebuild-ui-foundation.md §6.1]`). The GPUI-era evidence for
this discipline stands: 1,631 tests existed mostly on pure models `[VERIFIED docs/terminald.md §11]`,
and rustyfiles' `rf-core` shipped 160+ tests with no window and no disk `[PAIR docs/rustyfiles-adoption.md]`.

**V2 — contract tests at both boundaries.**
`codedon-api` ships a `contract/` directory of goldens: for each route, a request fixture and a
response/event fixture. Three harnesses run them: (a) in-process against the real router
(`tower::ServiceExt::oneshot` — the previously proven cheap path `[PAIR docs/rust-engine.md §Dependencies]`),
(b) over a real socket against the real binary, (c) against the **generated TS bindings** in a Vitest
test, so a drift between Rust types and the checked-in bindings fails CI. A schema-diff job fails if a
fixture changes without a version bump or an additive-only change. **No UI code may serialize a request
by hand**; the generated client is the only path.

**V3 — fake adapters and doubles, first class.**
Debug-build test doubles for every external protocol: `--fake-acp` (modes `mismatch`, `noload`,
`nonew`, `noinit`, `garbage`, `exit-early`, plus prompt commands `hello`, `flood N`, `big`,
`permission <kind> <inside|outside>`, `fs-read`, `fs-write`, `touch-file`, `wait`, `hang`, `exit`),
`--fake-lsp`, `--fake-dap`, `--fake-computer`. They are real separate processes speaking the real wire,
so tests exercise the transport, the state machine and the bounds without a network, a credential or a
model. The previous suite's entire ACP/LSP surface was testable because of this
`[PAIR docs/rust-engine.md §Tests]`; the rebuild keeps it as a first-class deliverable of each feature.

**V4 — UI tests in a browser, against a mocked command boundary, plus real-app runs.**
The web UI is a web app, so it is tested as one: Playwright against the Vite build with the Tauri
command layer mocked at the `invoke` boundary (the same `contract/` fixtures as V2, so the mock cannot
drift from the engine), and assertions made with `toMatchAriaSnapshot()` and an axe scan rather than
OCR — the UI decision's explicit reason for its test story `[PAIR docs/rebuild-ui-foundation.md]`,
and a direct upgrade over the previous `assert-ui.ps1` dump harness. A pixel snapshot exists only for
the surfaces where look is the contract (editor, terminal, diff). The *real* app is then covered by V5.

**V5 — real-app integration on both OSes.**
A harness launches the built app with a scenario file (JSON: steps → typed actions), drives it through
the local API and synthetic input, then asserts the *durable* outcome: files on disk, DB rows,
receipts, terminal sessions alive, process exit behaviour. Scenario 1 is the survive proof (close/kill
the UI, assert the terminal session survives, relaunch, assert reattach) — ported as a rebuild
acceptance test in week one of the terminal step. **CI matrix: `windows-2025` and `macos-14` are both
required**, and macOS is *not* allowed to be `continue-on-error` (the previous repo's macOS was audited
but never run by the author `[PAIR docs/platforms.md]`; that gap is a primary risk here and is closed by
hardware in CI from the first green build).

**V6 — the claims ledger and receipts.**
Two rules, inherited and enforced:
1. Every factual claim in `docs/` has a row in `docs/claims.md` with the **command that checks it**;
   CI runs `claims` for the cheap ones and a weekly job for the expensive ones. A claim that cannot be
   checked is deleted, not softened. The previous repository ran 174 claims this way
   `[PAIR docs/ARCHITECTURE.md]`.
2. Every release carries a receipt: what was built, on which runners, from which commit, with which
   test runs and signature verifications — produced by the same receipt engine the product ships.
   The release job fails if the receipt's verdict is not `verified`.

**V7 — mutation budget + property tests + forbidden constructs.**
- Property tests with a naive reference implementation for the pure models (random position-mapping
  round-trips over mixed-script text; random save/conflict sequences; random queue policy sequences;
  random receipt evidence sets) — the test that catches a model that only handles the happy path.
- A **mutation-testing budget** on the pure crates (e.g. `cargo mutants` on `codedon-document`,
  `codedon-receipt`, `codedon-agents` queue) run nightly with a minimum killed-mutant ratio that may
  only ratchet up, plus a Vitest coverage/mutation floor on `src/lib/**` view-models. This is the direct
  answer to "green tests that test nothing".
- `todo!()`/`unimplemented!()` denied by lint in `crates/`; `#[allow(dead_code)]` requires a comment
  naming the reason; `panic!` in library crates is denied except for documented invariant violations
  (use typed errors). In TS: no `any` in `src/lib/**` (lint), no non-null assertions without a comment,
  and `strict` TS everywhere.
- `cargo deny` licence allow-list + advisory DB + duplicate-version warnings; `cargo vet` (optional,
  audited incremental) for the shipping graph; **pnpm's licence list** checked against the same
  allow-list (§12.3).

**V8 — performance budgets as tests.**
Recorded, machine-checked budgets with a stored baseline JSON: engine cold start; app cold start to
interactive (Tauri + webview); editor open 10 MB file and keystroke → painted p95 (CM6);
completion request → list painted p95; **terminal throughput (MB/s) and 60 fps at 200×60 through the
Tauri IPC path (§5.1)**; search over a 100k-file tree; memory (webview RSS + engine RSS). A regression
> 20 % fails the nightly job with the recorded numbers; docs quote the numbers, not adjectives.

**What this costs, honestly.** V1–V8 is a real engineering investment — roughly one engineer-quarter
of the first year — and it is the only mechanism that survives "an agent wrote 60 % of this". The
alternative (review everything by hand) does not scale and is not verifiable.

**V-ADRs.** *Chosen:* the eight mechanisms above. *Rejected:* coverage-percentage gates (a metric that
agents optimise trivially); "golden screenshots only" (pixels without semantics hide model bugs);
end-to-end-only (too slow, too flaky to be the main net). *Falsifier:* if the mutation job's cost
exceeds its value on the pure crates, reduce scope per crate but keep it on `receipt` (the component
whose bugs are silent).

## 11. Migration and reuse: what is carried over, and what is thrown away

The previous repository is **evidence and a parts bin**, not a parent commit. Three lists, each with
the licence and the proof.

### 11.1 Carried over as code (vendored or ported)

| # | component | origin | licence | evidence it works | what changes in the rebuild |
| --- | --- | --- | --- | --- | --- |
| 1 | `codedon-terminald` (daemon + client + protocol) | Orca `native/orca-terminal-host`, commit `1d0dee0` | **MIT** (© 2026 Lovecast Inc.) `[PAIR docs/terminald.md §11]` | 26 tests; 47-check survive proof; ConPTY verified; 2 Windows integration tests | vendor under `vendor/terminald`; add minor-version negotiation + `workspace` tag on sessions (§5.3); no protocol rewrite |
| 2 | paste guard (bracketed-paste judge) | opencode-rune `features/terminal-surface/src/paste.rs`, commit `301cf1b` | **MIT** (© 2026 Anomaly) `[PAIR docs/opencode-rune-adoption.md §2]` | 44 new desktop tests; capture-asserted | port the pure `judge`/`without_last_break` logic into `src/lib/terminal/pasteGuard.ts` as a Vitest-tested view-model (the renderer moved to xterm.js; the rule did not change); attribution header |
| 3 | prompt queue / outbox state machine | opencode-rune `features/inbox/src/queue/*` | **MIT** | engine unit tests + 45 ACP integration tests; queue strip capture `[PAIR docs/agents.md]` | port into `codedon-agents`; move storage from `meta.json` blob to its own table + events |
| 4 | receipt engine (`receipt/1`, verdict, admissibility, in-toto export) | first party (previous repo) | MIT OR Apache-2.0 | 23 unit + 15 integration tests incl. 8 fail-closed cases; real CLI exit codes `[PAIR docs/rust-engine.md §Verification receipts]` | extract into `codedon-receipt` **as-is** (pure), then wire to the new evidence sources (terminal, computer use) |
| 5 | ACP session machine, permission matrix, `fs/*` gate, adapter registry | first party | MIT OR Apache-2.0 | 44 integration tests, 19-case matrix, fake-adapter suite `[PAIR docs/rust-engine.md §ACP session engine]` | port to `codedon-agents`; replace hand-rolled RPC types with the `agent-client-protocol` crate (Apache-2.0) and keep the tests as conformance |
| 6 | LSP product logic: registry, detection, project config, edit safety | first party | MIT OR Apache-2.0 | 25+18+11 tests; measured warm hover 2.8 ms `[PAIR docs/rust-engine.md §Language server routes]` | keep the logic; protocol plumbing moves to `async-lsp` + `lsp-types` (§4.1 E5) |
| 7 | bulk-rename engine (swap-safe plan, validation) | rustyfiles `rf-core/src/rename.rs`, v1.0.6 | **MIT** (© 2026 Özer Güzel) `[PAIR docs/rustyfiles-adoption.md]` | 14 tests; swap-safe temporary-name plan | port into the files/rename model; keep `regex` find/replace mode |
| 8 | encoding detection + chunked line index for large/binary-ish files | rustyfiles `rf-core/src/textload.rs` | **MIT** | 5 tests; BOM/UTF-16/chardetng + chunked index | port into `codedon-document`; feeds the T3 viewer (§4.1 E4) |
| 9 | job table semantics: states, `interrupted` on restart, capped logs, redacted argv | first party | MIT OR Apache-2.0 | durable-job + workflow tests (44) `[PAIR docs/rust-engine.md §Durable job table]` | reimplement on the new schema; keep the honesty rules verbatim (raw argv never returned; 200-row retention; 500 KB log cap) |
| 10 | hunk parser + per-hunk review/attribution model | first party | MIT OR Apache-2.0 | git panel + review tests; `agent_session` heuristic documented `[PAIR docs/gpui.md §The full IDE layer]` | port the parser + model; attribution stays a labelled heuristic |
| 11 | MCP dual-era server (2026-07-28 + legacy) + tool vocabulary | first party | MIT OR Apache-2.0 | 21 tools/5 resources/4 templates; `server/discover` round-trip; 2026-07-28 negotiated `[PAIR docs/mcp-server.md]` | port into `codedon-mcp`, re-pointed at `/v1`; keep explicit `-32601` refusals |
| 12 | security-parity rules as a test suite (Host/Origin/token, root confinement, secret refusal, argv-only git) | first party | MIT OR Apache-2.0 | exercised across engine suites `[PAIR docs/rust-engine.md §Security parity]` | port as *tests first*, then implement the middleware they check. Step 5 ships `crates/core/tests/security_suite.rs` **first**: traversal/absolute/drive/UNC, symlink leaf, **Windows junction escape** (a directory reparse point is `is_symlink() == true` and is not walked, but direct access resolves outside the root — the boundary canonicalises the parent and refuses), VCS internals and `.codedon`, credential filename **and** content classification with the §7.4 policy, binary/oversize, outside-root writes, a check-to-write link race, the >260-character Windows path, and volume case/Unicode collisions. *(updated by research E30)* |
| 13 | terminal restore record shape + side-tabs rule | opencode-rune `persist.rs`/`side_ops.rs` | **MIT** | restore + side-tab captures `[PAIR docs/opencode-rune-adoption.md §2]` | port as view-models + shell records; **decouple ids** (§5.2) |
| 14 | packaging/signing pipeline design (order, missing-secret warning, draft-first, one version source) | first party docs (`process-playbook.md §4.3`, `distribution.md`, `installer.md`) | MIT OR Apache-2.0 | the previous MSI existed and was tested; signing matrix documented from a shipping org | reimplement scripts for the new tree; keep the order and the honesty rules |

**Also carried over, and it is the most valuable thing in the old repo:** the *evidence discipline* —
claims with commands, measured numbers instead of adjectives, fail-closed verification, "what remains
(honest gaps)" sections, `[VERIFIED]`/`[UNVERIFIED]` labelling. This document is written in it.

### 11.2 Reused as dependencies (not code)

`axum`, `tokio`, `serde`/`serde_json`, `tracing`, `clap`, `uuid`, `chrono`, `rusqlite` (bundled),
`ignore`, `notify`, `regex`, `sha2`, `similar`, `toml`, `glob`, `tower`, `rmcp` — all previously
audited `[VERIFIED docs/rust-engine.md §Dependencies]`; scaffold steps 3–5 pin the concrete stack:
`axum` 0.8.9, `tower-http` 0.7.1, `tokio` 1.54.1, `rusqlite` 0.43.0, `sha2` 0.11.3, `hex` 0.4.3,
`crc32fast` 1.5.6, `atomic-write-file` 0.3.1, and (step 5) `ignore` 0.4.35, `notify` 9.0.0,
`notify-debouncer-full` 0.8.0, `tokio-stream` 0.1.19 and macOS-only `unicode-normalization` 0.1.26;
plus `tree-sitter` (index only),
`encoding_rs`, `chardetng`, `memchr`, `alacritty_terminal`, `portable-pty`, `interprocess`,
`agent-client-protocol`, `async-lsp`, `lsp-types`, `crash-handler`, `minidumper`, `keyring`, `windows`,
`objc2`, `tauri` + its plugins — table in §12.1.

**Adopted as web dependencies (not Rust code):** CodeMirror 6 / Lezer, xterm.js + addons, the chosen
view framework (Svelte 5 or React 19), Vite, TypeScript, Vitest, Playwright — table in §12.1b.

### 11.3 Thrown away (with the reason)

| thrown away | why |
| --- | --- |
| **the Python engine** (`tools/studio.py`, 30k+ lines) | a second runtime to ship, sign and explain; the flip already proved the Rust engine is the product. Its *behaviour* is the spec; its code is not carried. |
| **the browser-hosted product** (`tools/studio_ui/` served by a Python stdlib server, "the web app is the product") | a different product: no native windows, no OS integration, no real terminal, no installable app. *The webview as the shell's rendering technology is adopted* (Tauri); the browser as the delivery model is not. |
| **the Rust editor/text/GPU shell plan** (rope buffer, shaped renderer, `codedon-editor`, `codedon-highlight`, GPUI) | superseded by the UI decision: CodeMirror 6 owns text and highlighting, so building a second text engine would duplicate a commodity and re-open bidi/a11y as research (E1–E2). **This is a decision change, not a postponement.** |
| **`codedon-highlights` (Rune's 80 lexers)** | correct for a Rust-rendered editor, redundant under CM6/Lezer `[PAIR docs/rune-adoption.md]`; the crate stays a known-good fallback if a native shell ever returns (the Rune fallback path). |
| **Electron as the shell, Rune UI, GPUI, egui** | the UI decision's own gates: Electron's ~150 MB and heavier security surface, Rune's unreleased status, GPUI's frozen crate and missing bidi/a11y, egui's text limitations `[PAIR docs/rebuild-ui-foundation.md §6.4]`. xterm.js and CodeMirror 6 *are* adopted inside the Tauri shell. |
| **the Orca PowerShell computer-use runtime** (142 KB `runtime.ps1`) | **rejected as a shippable base after an AMSI/Defender false positive**; a scripted driver is an untyped attack surface and fails on locked-down machines (§7.3). |
| **the multi-tenant token/quota layer** | a hosted-mode feature that was half-applied (12 families returned `501`); v1 is single-user with `workspace_id` (§2.6). |
| **the catalogue/library as a core concept** | the IDE must not grow library-shaped fields; library is a consumer crate (§1, W4). |
| **the 643 KB `app.rs` monolith and the per-character editor renderer** | unreviewable, and the measured cause of the latency/text gaps `[PAIR docs/editor-surface-research.md §12]`; the rebuild's UI is view-models + thin routes with a mandated seam (§3.2 rule 6). |
| **the `Vec<String>` buffer + 100 full-buffer undo snapshots + 1 MiB editable cap** | O(n) edits, memory spikes, and a product limit that generated code and logs break (§4.1 E4); CM6 provides the buffer and undo grouping. |
| **`--python-engine` proxy + `501 engine_route_not_migrated` fallbacks + route-parity tables** | migration scaffolding; the rebuild has one implementation and a versioned contract (W2). |
| **the pane-id-as-durable-session-id design** | produced documented restore limits (one-pane-deep reattach, argv+cwd heuristics) `[PAIR docs/terminald.md §8.3, §10]`; replaced by durable opaque ids (§5.2). |
| **libghostty-vt, termwiz, `birdcage` (GPL), `nucleo` (MPL)** | build/support cost, duplication, or licence (birdcage is GPL-3.0, out of policy; nucleo is MPL-2.0 so file-level copy is forbidden and we do not need it) `[PAIR docs/ecosystem-adoptions.md §4]`. |
| **the old preset table baked into the desktop** | replaced by a registry with capability flags (§6.6), because "which harnesses exist" is data, not code. |
| **the Python workers** (scaffolder, reposcrap, packed `codedon-tools.exe`) | product-specific tooling for the library line; not core, and not needed by the IDE. |

### 11.4 Migration stance

There is **no upgrade path from the old app's data** in v1: different process model, different schema,
different product boundary. The old repo stays runnable as the fallback (as `README.md` says). If a
user needs their receipts, the receipt format is the same `receipt/1` JSON and imports by file. This is
a deliberate simplification: a migration layer would freeze the old schema into the new one.

---

## 12. Dependency and licence table

Policy: **MIT, Apache-2.0, BSD (2/3-clause), ISC, CC0, Unlicense, Zlib, BSL-1.0**. Tolerated with a
written per-crate exception: **MPL-2.0** for unmodified dependencies only. **Banned**: AGPL, GPL,
LGPL, FSL, SSPL, Commons-Clause, and any crate with no licence file (the old repo's rule: indexed,
never copied `[PAIR scraplibrary/AGENTS.md §17]`). The enforcement list in `deny.toml` now names every
policy family: at scaffold step 5 it gained **`CC0-1.0`** (`notify`) and **`BSL-1.0`** (`xxhash-rust`)
— measured to *fail* without them — plus **`Unlicense`** for policy alignment; `LICENSES/CC0-1.0.txt`,
`LICENSES/BSL-1.0.txt` and `LICENSES/Unlicense.txt` were added with the step that first shipped them.
`cargo-deny` stays pinned at 0.22.2 because the non-SPDX `Unlicense/MIT` spelling is parsed as a
disjunction there. *(updated by research E32)*

### 12.1 Direct dependencies

| crate | version (pin) | licence | evidence | used by |
| --- | --- | --- | --- | --- |
| `axum` | 0.8 | MIT | `[VERIFIED docs/rust-engine.md §Dependencies]` | engine |
| `tokio` | 1 | MIT | same | engine, all async |
| `serde`, `serde_json` | 1 (JSON `preserve_order` off — we define order) | MIT OR Apache-2.0 | same | everything |
| `tracing`, `tracing-subscriber` | 0.1 / 0.3 | MIT | same | engine, UI log |
| `rusqlite` | =0.43.0 (`bundled`, `backup`) | MIT (SQLite: public domain) | `[VERIFIED crates.io API 2026-12-02; bundled SQLite 3.54.1 measured]` | storage, index |
| `sha2` | =0.11.3 | MIT OR Apache-2.0 | `[VERIFIED crates.io API 2026-12-02]` | migration checksums, receipts, snapshots |
| `hex` | =0.4.3 | MIT OR Apache-2.0 | same | migration checksums |
| `crc32fast` | =1.5.6 | MIT OR Apache-2.0 | same | `CDR2` draft checksums |
| `atomic-write-file` | =0.3.1 | **BSD-3-Clause** | same; licence already allow-listed | draft/settings/engine.json atomic replace |
| `ignore` | `=0.4.35` | Unlicense OR MIT | `[VERIFIED crates.io API 2026-12-02]` | walker + `IncrementalIgnore` (step 5 tree listing/watcher; step 8 index walker) |
| `globset` (via `ignore`) | `=0.4.22` | Unlicense OR MIT | same | user glob patterns (search filters, task patterns); `literal_separator(true)` |
| `notify` | `=9.0.0`, `default-features = false, features = ["macos_fsevent"]` | **CC0-1.0** | `[VERIFIED source + crates.io 2026-12-02]` | watcher (step 5). **Not "default-features off"**: on macOS FSEvents compiles unconditionally and needs that feature's objc2 crates |
| `notify-debouncer-full` | `=0.8.0` (same `macos_fsevent` feature) | MIT OR Apache-2.0 | same | debounce + rename stitching; its **recommended cache is not used** (walks the tree in `watch()`, 531–619 ms/10k files measured) |
| `tokio-stream` | `=0.1.19` (`sync`) | MIT | same | SSE fan-out (`ReceiverStream`) |
| `unicode-normalization` | `=0.1.26` (**macOS only**) | (MIT OR Apache-2.0) AND Unicode-3.0 | same | NFC registry keys; never on Windows |
| `sha2` | `=0.11.3` | MIT OR Apache-2.0 | same | `FileDigest` (already in the step-4 set) |
| `regex` | 1 | MIT OR Apache-2.0 | `[VERIFIED docs/rust-engine.md]` | search, rename |
| `toml` | 0.8 | MIT OR Apache-2.0 | same | manifests/tasks |
| `glob` | 0.3 | MIT OR Apache-2.0 | same | workspace globs |
| `tower` | 0.5 (`util`) | MIT | same | in-process router tests |
| `clap` | 4 (derive) | MIT OR Apache-2.0 | same | binaries |
| `uuid` | 1 (v4, v7) | Apache-2.0 OR MIT | same | ids |
| `chrono` | 0.4 (`clock`) | MIT OR Apache-2.0 | same | timestamps |
| `base64` | 0.22 | MIT OR Apache-2.0 | same | evidence encoding |
| `rmcp` | 3.x | Apache-2.0 | `[VERIFIED engine/Cargo.toml comment; docs/rust-engine.md §Tool runs]` | MCP client (verify) + server types |
| `agent-client-protocol` | 5.6.1 | Apache-2.0 | `[VERIFIED docs/permissive-alternatives-2.md]` (crates.io + LICENSE) | ACP client |
| `tree-sitter` | 0.25.x | MIT | `[VERIFIED docs/editor-surface-research.md §8]` | index symbol extraction only |
| `tree-sitter-<lang>` | pinned per grammar | MIT (per grammar) | `[UNVERIFIED — verify each at scaffold step 8]` | grammar pack for the index |
| `similar` | 2 | Apache-2.0 OR MIT | `[VERIFIED docs/rust-engine.md §Dependencies]` | three-way merge / diff hunks |
| `encoding_rs`, `chardetng` | 0.8 / 0.1 | MIT OR Apache-2.0 | `[UNVERIFIED — verify at scaffold step 4]` | encoding detection (`codedon-document`) |
| `memchr` | 2 | MIT OR Unlicense | `[VERIFIED docs/rust-engine.md]` | line scanning |
| `ts-rs` or `typeshare` | matched | MIT OR Apache-2.0 | `[UNVERIFIED — choose and verify at scaffold step 2]` | Rust → TS bindings |
| `alacritty_terminal` | `=0.26.0` | Apache-2.0 | `[VERIFIED docs/ecosystem-adoptions.md §2.12]` | terminald's headless grid |
| `portable-pty` | `=0.9.0` | MIT | same | terminald PTY |
| `interprocess` | 2 | MIT | `[UNVERIFIED — verify at scaffold step 9]` | named pipes (terminald, Windows) |
| `async-lsp` | 0.2.x | MIT OR Apache-2.0 | `[VERIFIED docs/ecosystem-adoptions.md §2.11]` | LSP client |
| `lsp-types` | 0.97 | MIT | same | LSP types |
| `keyring` | 4.2 | MIT OR Apache-2.0 | `[VERIFIED crates.io API, 2026-12-02]` | secrets |
| `crash-handler` | 0.8.1 | MIT OR Apache-2.0 | `[VERIFIED docs/ecosystem-adoptions.md §2.3]` | crash capture |
| `minidumper` | 0.11.0 | MIT OR Apache-2.0 | same | dump server |
| `windows` | 0.62.x | MIT OR Apache-2.0 | `[VERIFIED docs/rust-ecosystem-survey.md, docs/ecosystem-adoptions.md §2.1]` | UIA, WinVerifyTrust, input, toasts |
| `objc2` + framework crates | 0.6.x / matched | MIT | `[UNVERIFIED — verify at scaffold step 12]` | macOS AX, pasteboard, code signing checks |
| **`tauri` + `tauri-build` + `tauri-plugin-{dialog,fs,shell,opener,notification,clipboard-manager,deep-link,single-instance,updater,autostart,window-state,process,os}`** | Tauri `2.12.x` pinned exactly | MIT OR Apache-2.0 | `[VERIFIED docs/rebuild-ui-foundation.md §0]`; **per-plugin licences recorded in `THIRD_PARTY.md` at scaffold step 6** `[UNVERIFIED per plugin]` | the app shell (`src-tauri`) |

**Dev/build only:** `cargo deny` (MIT OR Apache-2.0), `cargo nextest` (MIT OR Apache-2.0),
`tempfile` (MIT OR Apache-2.0), `insta` (Apache-2.0), `proptest` (MIT OR Apache-2.0),
`cargo mutants` (MIT OR Apache-2.0) `[VERIFIED docs/gpui.md]`.

Transitive and named for the licence table: `notify-types` 2.3.1, `file-id` 0.2.3, `walkdir` 2.5.1,
`same-file` 1.0.6, `xxhash-rust` 0.8.21 (**BSL-1.0**, unconditional inside `notify`), `bstr`,
`aho-corasick`, `memchr`, `crossbeam-deque/epoch`, `rustc-hash`, a second `windows-sys` 0.60.
Rejected and named: `jwalk` (no ignore semantics; index watch-list), `wax` (different dialect,
placeholder `pori =0.0.0`), `watchexec`, `hotwatch`, `notify-debouncer-mini`, `glob`, `globwalk`,
`blake3`, `xxh3`, `ringbuf`, `async-broadcast`, `dunce`, `gix` (v1), `git2` (**its bundled libgit2 is
GPL-2.0 with a linking exception; the metadata-level licence gate cannot see it**), `command-group`,
`duct`, `xshell`, `zxcvbn`, the Rust secret scanners. *(updated by research E31)*

**Measured cost of the step-4 storage set** `[MEASURED scaffold step 4,
tools/gen_third_party.py]`: the shipped-platform registry graph grows from 104 to **132**
components (+28, union of Windows/macOS) for `rusqlite` `bundled`+`backup` (with
`libsqlite3-sys`/`cc`/SQLite), `sha2`/`hex`, `crc32fast` and `atomic-write-file` plus their
transitive closure; every licence is inside the `deny.toml` allow-list, and the only licence text
the step adds is `LICENSES/Zlib.txt` (`foldhash` via `hashbrown`). The research's own probe measured
the larger config closure separately (+68 packages for `schemars`+`jsonschema`), which is why the
config step must re-weigh that choice (research R-S9).

### 12.1b Web dependencies (npm — audited like Rust)

| package | licence | role |
| --- | --- | --- |
| `@tauri-apps/api`, `@tauri-apps/plugin-*` | MIT OR Apache-2.0 | IPC/event/clipboard/dialog bindings for the plugins above |
| CodeMirror 6 (`@codemirror/*`, `@lezer/*`, `@codemirror/lang-*`) | MIT | the editor, parsing, highlighting, search, a11y |
| `xterm` / `@xterm/addon-*` (fit, search, web-links, webgl) | MIT | the terminal renderer |
| Svelte 5 **or** React 19 + `vite` + `typescript` | MIT / MIT / Apache-2.0 | the web UI framework and build, per the UI decision |
| `vitest`, `@playwright/test`, `@axe-core/playwright` | MIT / Apache-2.0 / MPL-2.0 (axe-core) | tests; the axe-core MPL is the one **written exception** (MPL-2.0, unmodified, dev-only) if it stays dev-only — otherwise swap for an MIT a11y checker |
| `pnpm` | MIT | package manager |

`[UNVERIFIED — scaffold step 6]` the exact package list and licences are recorded in
`THIRD_PARTY-WEB.md`; `pnpm licenses list --prod` is checked against the same allow-list, and the
axe-core exception is decided there (dev-only MPL is acceptable; shipped MPL is not, under this policy).

### 12.2 Excluded (and why each was considered)

| candidate | licence | status |
| --- | --- | --- |
| Cua `cua-perception` | **AGPL-3.0-only** | never shipped, never installed; the whole point of not selecting Cua as a base (§7.3) |
| Cua Spaces | **FSL-1.1-MIT** | not used |
| Orca's Electron app / JS | MIT but a different stack | not copied; the daemon only |
| Zed application source (the repo, not the crate) | GPL-3.0 (application) | **not used at all now** (GPUI was dropped with the UI decision). If GPUI were ever revisited: the crates.io package is Apache-2.0, source-level copying from the Zed repository is out of policy. |
| `birdcage` | GPL-3.0-or-later | sandbox alternative; out of policy, and archived `[PAIR docs/ecosystem-adoptions.md §4]` |
| `nucleo`/`nucleo-matcher` | MPL-2.0 | not adopted (palette ranking is a small TS view-model); if ever adopted, no file copying + a written exception |
| OmniParser | layered / AGPL history | vision fallback is a model call, not a bundled parser (§7.3) |
| UI-TARS Desktop | Apache-2.0 | an *agent*, not a driver; not adopted |
| Rune UI framework | MIT | the documented fallback shell; not adopted now `[PAIR docs/rune-adoption.md §Not taken, docs/rebuild-ui-foundation.md §6.2]` |
| libghostty-vt | MIT | not adopted (build/support, third VT model); revisit trigger in §5.5 T1 |
| `axe-core` in a shipped bundle | MPL-2.0 | acceptable **dev-only**; if it ever ships, replace it (written exception only for unmodified dev deps) |
| the previous repo's catalogue payloads | per-record | not relevant to core; the library build keeps the old licence rules |

### 12.3 Enforcement

1. `deny.toml` allow-list = the policy above; `cargo deny check licenses advisories bans sources` on
   every PR and in the release job against the **resolved shipping graph** (not the workspace graph).
2. **The web tree is audited too**: `pnpm licenses list --prod` against the same allow-list, a
   `pnpm-lock.yaml` drift check, and a no-postinstall policy (`ignore-scripts`, reviewed exceptions).
   Tauri plugins are Rust crates and therefore already in the `cargo deny` graph; their npm bindings are
   in the pnpm graph — both must pass.
3. A `[LICENSES]` directory with the full text of every first-party-compatible licence used, plus
   `THIRD_PARTY.md` (Rust/vendored) and `THIRD_PARTY-WEB.md` (npm) with one row per component (origin,
   version, commit/tarball hash, copyright, licence, modifications). Vendored crates carry their own
   upstream licence text.
4. **The installer is audited too**: a release job unpacks the installer payload (NSIS/MSI) and the
   `.app` bundle, scans every binary and every bundled JS bundle for embedded licence strings/debug
   sections, and asserts no AGPL/GPL/FSL text or symbol appears. (A dependency graph is necessary but
   not sufficient — a prebuilt DLL or a bundled chunk bypasses it.)
5. SPDX SBOM (Cargo + npm) attached to the release, with the receipt.

---

## 13. ADR index

Full reasoning for each id is in its section; this is the map.

| id | decision | section | falsifier (short) |
| --- | --- | --- | --- |
| P1 | engine daemon out of process; UI is a client | §2.7 | UI hitches traceable to HTTP round-trips |
| P2 | webview ↔ shell (Tauri IPC) + shell ↔ engine (loopback HTTP/JSON + SSE); token never in JS | §2.7 | transport dominates a user interaction |
| P3 | terminals in terminald | §5.5 | terminald cannot cross an upgrade window |
| P4 | computer use in a signed helper | §7.7 | TCC grants not stable with an embedded helper |
| P5 | `codedon-mcp` stdio + engine HTTP, dual-era | §6.7 | none expected |
| P6 | Tauri updater (minisign) **plus** platform-signature check | §9.7 | a platform that cannot verify |
| P7 | gated restarts; interrupted work is marked | §2.7 | gate is felt as an obstacle |
| P8 | one engine per data dir, exit 20 | §2.7 | shared-machine requirement |
| P9 | single-user, multi-workspace, no tenant tokens | §2.7 | hosted mode lands |
| W1 | 16 crates, downward-only deps, TS is views only | §3.5 | crates that only satisfy the diagram; a rule duplicated in TS |
| W2 | `/v1` + handshake + contract goldens + generated TS bindings | §3.5 | version skew impossible in practice |
| W3 | no interpreted runtime in the product | §3.5 | a parser with no permissive Rust crate |
| W4 | library is a consumer crate, not core | §3.5 | the product *is* the library |
| E1 | no text engine in Rust; CM6 owns text | §4.3 | CM6 fails a hard requirement → Rune fallback shell |
| E1.2 | save/conflict protocol in Rust; never auto-overwrite | §4.1 | a data-loss report from a save path |
| E1.3 | position mapping is a Rust type; every crossing uses it | §4.1 | a CJK/emoji offset bug reaching a user |
| E2 | Lezer/CM6 highlighting; tree-sitter only for the index | §4.3 | a language with no Lezer and no reasonable tree-sitter |
| E3 | editor view contract (50k lines, IME, bidi, a11y, no sync scans) | §4.1 | a recorded acceptance failure at step 7 |
| E4 | three large-file tiers, read-only viewer, never truncate | §4.3 | budgets missed on the benchmark |
| E5 | LSP in the engine | §4.3 | completion p95 dominated by the hops |
| E6 | DAP first-party client | §4.3 | a mature permissive DAP crate appears |
| E7 | generated TS/Rust bindings; no product rule in TS | §4.3 | shell hop is the dominant latency for a keystroke action |
| T1 | keep terminald; xterm.js renders | §5.5 | reflow/kitty graphics/sixel become requirements |
| T1b | Tauri-IPC byte throughput ≥10 MB/s | §5.5 | measured throughput/latency miss |
| T2 | durable ids ≠ presentation ids | §5.5 | mapping errors → stronger mapping tests |
| T3 | four terminal tools with staged proof | §5.5 | TUIs un-drivable → a fifth verb, not scraping |
| A1 | ACP is the protocol surface; PTY for TUIs | §6.8 | ACP coverage collapses (terminal fallback) |
| A2 | no first-party model loop | §6.8 | ACP coverage collapses *and* a local model need is proven |
| A3 | queue/outbox in the engine | §6.8 | user confusion in testing |
| A4 | subagents only when reported | §6.8 | harnesses diverge → one enum, still no inference |
| A6 | receipts derived, never authored | §6.8 | an external format requires a probability field |
| A7 | dual-era MCP with explicit refusals | §6.7 | none expected |
| A8 | harness registry, not presets | §6.8 | user entries become a support burden |
| C1 | contract + receipts before driver | §7.7 | UIA cannot do background delivery → targeted PostMessage |
| C2 | native Rust driver, not Cua | §7.7 | native tree coverage materially worse **and** Cua audit passes |
| C3 | no script runtime in the driver | §7.7 | none (security rule) |
| C4 | safety tiers + human yield | §7.5 | measured need for unattended action |
| C5 | signed embedded helper on macOS | §7.7 | TCC instability across updates |
| S1 | SQLite + hand-rolled migrations | §8.7 | migration complexity earns a framework |
| S2 | files for artifacts, DB for indexes | §8.7 | a receipt needs relational queries |
| S3 | keyring for secrets | §8.7 | headless mode without a keychain |
| S4 | crash-draft journal | §8.7 | false "recovered" prompts |
| L1 | native platform services in `src-tauri`, no scripts | §9.7 | a feature with no Tauri plugin or native binding |
| L2 | Tauri bundler: per-user NSIS + universal DMG; MSI optional | §9.7 | NSIS unreliable in practice, or MSI becomes majority |
| L3 | updater: manifest signature **and** platform signature | §9.7 | a platform the OS cannot verify |
| L4 | local-first crash reporting | §9.7 | support volume makes opt-in impractical |
| V1–V8 | verification system | §10 | mutation cost exceeds value on a crate |

---

## 14. The first ten scaffold steps

Each step has a **gate**: the evidence that must exist before the next step starts. No step is done
because the code compiles. Order is chosen so that every later step has a working version handshake,
a database, a test harness and a way to prove itself.

**Step 1 — repository skeleton, workspace, gates.**
`Cargo.toml` workspace (resolver 3), `rust-toolchain.toml`, `[workspace.lints]` (§3.4), `deny.toml`,
`LICENSES/`, `THIRD_PARTY.md`, `.github/workflows/ci.yml` (fmt, clippy `-D warnings`, `cargo test
--workspace --locked`, `cargo deny`, `cargo metadata` DAG check), `docs/DECISIONS.md` updated to point
here.
*Gate:* CI green on `windows-2025` **and** `macos-14`; a fixture crate that depends on an AGPL crate
fails `cargo deny` (proving the gate bites, not just exists); the DAG check rejects a deliberate
`codedon-api → codedon-core` edge.

**Step 2 — `codedon-model` + `codedon-api`.**
Ids, path algebra (absolute/root-relative/URI/display, normalisation, case rules on Windows), error
code vocabulary, event envelope, `/v1` request/response types for `health`, `workspaces`, `files`,
`events`. A `contract/` fixture directory with a version stamp.
*Gate:* unit tests for path algebra including Windows drive/case/UNC cases and POSIX symlinks; serde
round-trip goldens; a schema-diff test that fails on an unannounced breaking change.

**Step 3 — `codedond` skeleton (transport, auth, lifecycle, single instance).**
Loopback bind, token file `0600`, `engine.json`, pid record + lock (exit 20 on a second instance),
Host/Origin/token middleware, `/v1/health`, graceful shutdown, `codedond serve|status|stop|doctor`.
*Gate:* integration test spawns the real binary, reads `engine.json`, health-checks, proves a second
instance exits 20, proves a bad token is 401 and a foreign `Origin` on `POST` is 403 **before** any
side effect; proves a `Host` outside the loopback allow-list is 403 even with no `Origin`; proves a
trickled request body is refused at the request deadline; proves `POST /v1/shutdown` with an open
long-lived request exits within 3 s with code 0; proves 100 half-open sockets do not prevent
shutdown; proves a panicking handler is a 500 and the daemon survives; proves the token string
appears in no file except the token file; a `doctor` run prints resolved paths, lock state and the
contract pair. *(updated by research E12; delivered at scaffold step 3)*

**Step 4 — `codedon-storage` (schema, migrations, journal).**
DB open/create, WAL, migration runner, initial tables (§8.2), write-behind skeleton, single-writer
lease, crash-draft journal file format.
*Gate:* fresh-DB migration test (all 15 tables, `user_version`, second open is a no-op); a "DB from a
newer version refuses to open" test (`db_from_newer_version`, exit 1); a "modified applied
migration refuses to start" test (`db_migration_modified`, no writes) and a removed-migration
refusal; a failed migration rolls back in full (no table, no ledger row, `user_version` unchanged)
and the database reopens cleanly; a previous-version fixture applies and asserts rows; the
pre-migration `VACUUM INTO` snapshot is verified immutable (`?immutable=1` + `quick_check`) and
retention keeps 2; CRLF/LF checksum stability; `PRAGMA journal_mode` returns `wal` after a reopen;
`PRAGMA compile_options` contains `ENABLE_FTS5` and a real `fts5` table round-trips; the JSON
functions work; a reader connection cannot write; `PRAGMA defensive=ON` has a tested observable
effect (FTS5 shadow-table write refused) or is recorded as not load-bearing; write-behind: 2,000
rows through the channel, coalescing last-write-wins, Tier-0 ack is durable before the callback,
ordering, bounded-channel backpressure (Tier-0 deadline → `storage_busy`), dirty-map cap, and a
shutdown flush; a `TerminateProcess`/`kill -9` test proves a typed draft is recovered (and that a
clean quit does not prompt), plus CRC-corruption discard, truncation, unknown-version ignore,
oversize skip and retention/dir caps; a non-local data dir is refused with `data_dir_not_local`
before the lock; `VACUUM INTO` produces a snapshot that opens and passes `integrity_check`;
`doctor` reports SQLite version/features, schema, `quick_check`, WAL/checkpoint, backups, drafts and
the clean-shutdown marker; the step-3 gate stays green. *(updated by research E13/E25; delivered at
scaffold step 4)*

**Step 5 — `codedon-core` (workspace registry, fs boundary, watcher, events).**
Workspace registry (ids, `.codedon/workspace.json` marker, volume-sensitive root keys, trust, limits,
open/close), confined fs read/write/list/rename (canonical containment, symlink/junction refusal, VCS
and secret policy, 1 MiB write / 4 MiB read caps, atomic writes, SHA-256 digests), `ignore`-based
one-level listing and walk, **one** `notify` supervisor for all roots (debounce, rename stitching, lazy
bounded `FileIdCache`, rescan/overflow gaps, PollWatcher on network volumes), the SSE event bus (ring
of Event|Gap frames, broadcast fan-out, `Last-Event-ID` replay, gap classification) and the 12 contract
routes; contract revision 3 (`SseGap`/`GapReason`, trust route, `FileMeta.sensitive`,
`FileEntry.ignored`, `CoreHealth`). Core stays **model-only**: the engine maps `CoreError` and persists
`RegistryCommand`s. Jobs and git are *not* this step.
*Gate:* the security suite of §11.1 #12 (with junction, VCS, secret, long-path, link-race and
case/Unicode cases) passes as the *first* tests written; every route has an in-process + real-binary
test with the contract codes/statuses; SSE replay/no-silent-gap/dropped/overflow/shutdown tests pass;
watcher rename (stitched when observed, honest delete+create when not) passes on Windows **and** macOS;
registry identity tests (case/Unicode/junction/marker/limits/trust/nested); `cargo deny` green with the
three new licence ids; ring memory ≤ 32 MiB; walk 10k ≤ 50 ms and `watch()` 10k ≤ 50 ms (the lazy
cache); `doctor` prints workspaces/watchers/ring/subscribers. *(updated by research E30/E35)*

**Step 5b — core git helper + job runner.**
Argv-only `git` (status/diff/hunks/worktrees) and the argv job runner (`tokio::process` + platform
tree-kill via Job Objects/process groups, caps, redacted argv, `interrupted` on restart).
*Gate:* the measured git latency recorded; cancel kills grandchildren on both OSes; 500 KB log cap; an
`interrupted` job on a killed engine; no shell string anywhere. *(added by research E35)*

**Step 6 — the Tauri shell + generated bindings + engine client.**
`apps/codedon` scaffold: Tauri 2.12 app, Vite + TS, the chosen view framework, strict CSP, the command
allowlist (`engine_health`, `workspace_*`, `terminal_*` stubs), the engine client in `src-tauri` (holds
the token; health/restart state machine), role-based menu model, and **generated TS bindings** from
`codedon-api` with a CI drift check.
*Gate:* the app launches on **both** OSes and shows engine connection state
(`connecting | ready | restarting | failed`); killing the engine mid-run moves the UI to `restarting`
and back without losing the window; the bindings check fails if a Rust type changes without regeneration;
a Playwright test runs the web UI with the command layer mocked and asserts an aria snapshot; a
`pnpm licenses list` check passes against the allow-list. The shell consumes `SseGap`/`EventId` cursors
from the generated bindings and its resync-on-gap rule is a view-model test; it never hand-parses SSE
frames. *(updated by research E40)*

**Step 7 — `codedon-document` + CodeMirror 6 integration.**
Position mapping (`UTF-16 ↔ UTF-8 ↔ line/col`), encoding detection, save/conflict protocol, three-way
merge inputs, large-file tiers, and the CM6 editor in the webview wired to open/save/dirty/conflict.
*Gate:* property tests for position mapping over mixed ASCII/CJK/emoji/CRLF; save/conflict tests for
`ok`/`conflict_external`/`conflict_base`/merge; **50k-line file open + edit + scroll** recorded;
IME composition on both OSes (recorded event trace / manual script) and NVDA/VoiceOver text editing
pass a written acceptance script — the two tests the old editor never had; keystroke→painted p95 stored.

*(No step "builds a text engine": that is the point of the UI decision. The large-file read-only viewer
is built with the index step if it slips; it is not on the critical path.)*

**Step 8 — `codedon-index` + `codedon-lsp`.**
FTS5 index (walker, symbol extraction, search ranking) and the LSP client pool/registry/edit-safety,
both engine-side, exposed through the shell commands the editor consumes.
*Gate:* code-index goldens on a fixture workspace; the index walker is the step-5 `ignore` profile with
`parents(true)`/`max_filesize` (one walker, not two); LSP tests with the `--fake-lsp` double on both
mechanisms (initialize, hover, completion, diagnostics, rename apply with `base_sha256` enforcement,
stale-edit refusal, outside-root refusal); a completion p95 measured through the two hops (E5).

**Step 9 — terminal: vendor `terminald`, wire xterm.js.**
Vendored crate builds and tests in the workspace; shell spawn-or-attach with the honest fallback
matrix; xterm.js + WebGL addon; snapshot replay into xterm.js; durable session ids; paste guard
(view-model); scrollback restore record.
*Gate:* the 26 daemon tests run in CI on both OSes; the **survive proof** ported (close window → CLI
read sees the marker → relaunch → same session id); **the Tauri-IPC throughput measurement** (≥ 10 MB/s
sustained, 60 fps at 200×60, input latency unaffected) recorded; the fallback matrix prints the real
reason for each row; a 1 MiB tail restore test with the "processes are gone" banner.

**Step 10 — agents: ACP client, session machine, queue, fake adapter first.**
`--fake-acp` double; handshake; session machine; permission matrix; `fs/*` gate; queue/outbox; adapter
registry/detection; event ring + JSONL; `codedon-mcp` exposing the terminal + agent + workspace tools.
*Gate:* the 19-case permission matrix and the queue state-machine suite pass against the fake adapter
over the real API; a fake-driven end-to-end turn produces `events.jsonl` and a resume that works; one
**opt-in** job records a real-adapter transcript (`opencode acp` or `dsh --profile acp`) and is allowed
to fail for credentials — reported, never faked; MCP `server/discover` negotiates `2026-07-28` and the
legacy `initialize` path both pass.

**Phase 2 (after step 10, not scaffold):** receipts wired to real evidence sources; computer-use driver
(Windows UIA first) behind the contract; DAP; packaging/signing/update pipeline; crash reporting;
`codedon-library`.

---

## 15. Risks

Ranked by (probability × cost if it lands), with the concrete mitigation and the falsifier that would
show the mitigation is not working.

| # | risk | P | impact | mitigation | early warning / falsifier |
| --- | --- | --- | --- | --- | --- |
| R1 | **macOS is never actually run** (the previous repo's biggest honesty gap: paths "audited, CI-added, never run by the author" `[PAIR docs/platforms.md]`) | high | fatal (half the market) | a real Mac in CI (`macos-14`) **and** one on a desk from week 1; every step's gate includes macOS for anything platform-adjacent; TCC/notarization/DMG tested on hardware each release | any PR whose macOS job is `continue-on-error` or skipped; a release whose DMG was never mounted on a real Mac |
| R2 | **WebView divergence** — WebView2 (Chromium) vs WKWebView (Safari) behave differently for text metrics, IME, focus, accessibility and CSS; the editor and terminal must behave the same on both | high | high (daily surface) | a **WebView parity suite** in CI on both OSes (aria snapshots, IME scripts, text-metrics assertions, the same interaction list); no platform-specific CSS forks without a recorded reason; the UI decision's own risk register is the input `[PAIR docs/rebuild-ui-foundation.md §9]` | a bug reproducible on one webview only; a fix requiring `-webkit-`/Edge-only branches in core components |
| R3 | **Editor integration quality** (CM6 ↔ engine ↔ LSP/DAP): dirty/conflict drift, position-mapping bugs in CJK/emoji, completions arriving late through two hops | high | high (an IDE is judged here) | E1.2/E1.3/E5 as acceptance tests (property-based mapping, conflict matrix, completion p95); the external-editor rule (never auto-overwrite); a "same file edited by agent" test as a first-class scenario | a data-loss report from a save; a reported cursor/offset bug in a non-ASCII file; completion p95 above the recorded budget |
| R2b | **Tauri-IPC terminal throughput**: terminal bytes now cross the webview boundary | medium | high (terminal feel) | measured at scaffold step 9 before the terminal feature is called done (≥10 MB/s, 60 fps at 200×60); chunking/coalescing first, a loopback WebSocket inside the app as the fallback (§5.1) | a TUI that visibly lags or drops frames under output; input latency under load above one frame |
| R2c | **TS/Rust seam discipline decays** (product rules creeping into TypeScript, hand-written IPC types) | medium | medium (the fallback re-host becomes a rewrite) | generated bindings + CI drift check; no framework imports in `src/lib/**`; code review rule (W1, rule 6); the Rune fallback re-host is the falsifier test | a business rule with two implementations; a PR editing a checked-in binding |
| R4 | **Network of agent protocols shifts** (ACP spec churn, harnesses shipping different profiles) | medium | medium | ACP crate pinned; conformance tests are the adapter's own transcript; the terminal backend is a universal fallback; registry is data | an adapter ships a breaking protocol change with no ACP mode for > 1 release |
| R5 | **Computer-use driver cost** (6–8k lines x2 OSes) exceeds value | medium | medium (a differentiator, not the core) | contract-first so the driver is swappable; Windows first (author's platform); phase 2; conformance set of 20 app tasks taken from OSWorld-2 failure modes, reported as pass-rate + receipts, never a benchmark claim | after the Windows driver lands, the 20-task pass rate is so low that the feature cannot be demoed; or the macOS AX work is estimated above one engineer-quarter |
| R6 | **Licence creep through transitive deps or prebuilt binaries** (Cua's AGPL perception is the canonical trap; a prebuilt DLL bypasses `cargo deny`) | medium | fatal (policy) | `deny.toml` + shipping-graph audit + installer/bundle binary scan (§12.3) + SBOM in the release receipt; vendored components carry their own licence text | a release artifact contains a licence string not in `THIRD_PARTY.md`; a crate's licence changes silently |
| R7 | **Multi-process complexity**: version skew, startup ordering, "which process is broken" | medium | medium (support load) | one contract, one transport, typed client, `codedond doctor`, an explicit state machine per process, contract goldens, and the restart-gating UX; every process writes its identity to its record file | support cases where the fix is "which binary to restart"; doctor output needing a human to interpret |
| R8 | **Agent-built codebase produces green-but-empty tests** | medium | high (silent) | V1 model-first + V7 mutation budget/property tests + V2 contract goldens + V6 claims ledger; review the *tests* as strictly as the code | mutation score flat while coverage rises; a golden updated in the same PR as the code with no explanation |
| R9 | **Verification/receipts over-engineered** into a feature nobody uses | medium | medium | v0 stays unsigned file-based with CLI + UI list; receipts are produced by the release job and by the product's own verify verb; no probability, no calibration, no dashboard before a user asks | receipts are written but never read; the UI surface has no entry point in a real workflow |
| R10 | **Storage on network/synced folders** (WAL + OneDrive/redirected AppData) | medium | medium (crashes people see) | volume detection + refuse/warn (§8.2); data dir must be local; documented | a corruption report where the data dir was a redirected folder |
| R11 | **Loopback API is a privilege boundary in name only** (same-user process can read the token) | medium | low-medium | documented as a single-user boundary; `0600` + per-user data dir; no network listener ever; token rotation on start; `Host`/`Origin` checks | a CVE-style report treating the local token as an auth boundary |
| R12 | **Upgrade restarts lose agent sessions** | medium | medium (trust) | restart gating + idle deferral; ACP resume (load/replay) offered; terminal sessions survive via terminald; interrupted sessions marked honestly | users describe the updater as "it killed my agent" |
| R13 | **Signing/notarization procurement** (Azure Trusted Signing account, Apple Developer ID) is an external blocker | medium | high (can't ship) | start procurement in week 1; until then ship unsigned with a visible warning, never a fake signature; the release job refuses to publish a "signed" channel without proof | a release blocked on a certificate after the product is otherwise ready |
| R14 | **Terminal daemon upgrade path on Windows** (no fd handover; exact protocol match) | medium | low-medium | minor-version negotiation (§5.3); restart daemon only when idle; document that a daemon restart ends sessions | an update that silently kills terminal sessions |
| R15 | **Scope drift back into the library product** | medium | medium (focus) | W4 boundary; library is a separate crate/product build; `codedon-core` has no catalogue types | a `library_*` type appearing in `codedon-model` |
| R16 | **Legal/trademark/marketing surface** of shipping an agent IDE (not architecture) | low | medium | out of scope here; flagged for the product owner | — |

**Step-5 risks (scaffold step 5, research R5-1…R5-19, compressed).** (a) The debouncer's recommended
`FileIdCache` walks the whole tree inside `watch()` (measured 531–619 ms/10k files) and follows
symlinks: replaced with a bounded lazy cache; falsifier is `watch()` > 50 ms on the 10k fixture. (b) A
rename of a file that predates the watch and was never observed degrades to delete+create on backends
without event trackers: accepted and tested. (c) A backend lapse is surfaced as a **replayable gap**
plus a capped rescan, never silence; a rescan beyond 10k changes publishes `rescan_required`. (d) A
Windows junction is a real escape and only canonical containment catches it; the first security suite
proves the refusal and the check-to-write race. (e) Network volumes poll and report degraded. (f) The
`notify` feature list is explicit (`macos_fsevent`) or the macOS build breaks. (g) The SSE cursor is an
`EventId`, and an unresumable cursor is a typed gap / 400, never a silently skipped range.
`doctor --json` prints the registry, watcher and ring/subscriber counters so a support bundle can show
them. *(updated by research E38)*

**The three risks that would make me change this design, in order:** R1 (macOS not real) — nothing else
matters if half the product is untested; R2 (WebView divergence) — the editor/terminal must feel the
same on both OSes or the UI decision's premise fails; R3 (editor/engine integration) — the IDE's daily
surface, and where the previous product's worst bugs lived.

---

## 16. Open questions this document does not settle

1. **Resolved during this pass (recorded here, not open):** the UI shell. `docs/rebuild-ui-foundation.md`
   chooses **Tauri 2.12 + TypeScript web UI + CodeMirror 6 + xterm.js**, with Rune as the documented
   fallback. This document is reconciled with it: the IPC is a two-hop model (§2.3), the Rust text/editor
   crates are dropped (§4.1 E1), the terminal renderer is xterm.js over the daemon (§5.1), the platform
   services are Tauri plugins in `src-tauri` (§9), and the UI test strategy is Playwright + Vitest (§10).
   What remains genuinely open is only the *fallback trigger* (measurement-based, owned by the UI doc).
2. **Whether the library/catalogue product ships at all** in the new repo, and if so as a build
   feature or a separate app (W4 says nothing in core depends on the answer).
3. **Sandbox enforcement on macOS.** The staged-copy + `fs/*` gate is decided; a kernel jail (seatbelt/
   App Sandbox) is not. If sandbox strength becomes a headline claim, macOS needs its own decision
   record — and the claim must not ship before it is true.
4. **Whether ACP stays the only protocol surface** after year one. If a major harness ships a better
   surface, the honest move is an adapter inside the engine, not a second UI contract.
5. **Session-log retention and privacy defaults** (how long transcripts are kept, whether they are
   exported to receipts). Architecture allows any policy; the product must pick one and state it.
6. **The exact web-UI framework choice** (Svelte 5 vs React 19) — deliberately not decided here; it is
   inside the UI decision's remit and does not change any boundary in this document.

---

## 17. Evidence index

**Previous repository documents read for this decision** (all under `../scraplibrary/docs/`, preserved
unmodified; quotes above cite the section):

`ARCHITECTURE.md` · `agents.md` · `competitor-dsh.md` · `computer-use-research.md` ·
`ecosystem-adoptions.md` · `editor-surface-research.md` · `gpui.md` · `installer.md` ·
`mcp-server.md` · `opencode-rune-adoption.md` · `opencode-rune-generalization.md` ·
`orca-terminal-research.md` · `permissive-alternatives-2.md` · `permissive-alternatives.md` ·
`platforms.md` · `process-playbook.md` · `receipt-design.md` · `receipt-implementations.md` ·
`receipt-standards.md` · `rust-acp-plan.md` · `rust-engine.md` · `rust-ecosystem-survey.md` ·
`rune-adoption.md` · `rustyfiles-adoption.md` · `terminald.md` · `ui-stack.md` · `distribution.md`.

**Code inventoried (read only, never copied)** in `../scraplibrary`:
`engine/Cargo.toml` + `engine/src/{acp,receipt,lsp,workflows,...}` (route and state-machine inventory),
`desktop/gpui/Cargo.toml` (pinned dependency set + licences), `tools/terminald` (protocol, tests,
limits), `tools/computer` (driver CLI contract; PowerShell runtime **rejected**),
`tools/highlights` (licence split), `tools/fmtmcp` (Rust MCP server), `tools/sandbox-spawn`.

**Live checks performed during this pass:** `crates.io/api/v1/crates/keyring` → `4.2.0`,
`license: "MIT OR Apache-2.0"`, fetched 2026-12-02.

**Companion decision document read in this repository:** `docs/rebuild-ui-foundation.md` — Tauri 2.12 +
TypeScript web UI + CodeMirror 6 + xterm.js, with its own scoring, gates and fallback. This document is
reconciled with it and marks every section the shell decision changed. `docs/DECISIONS.md` records the
pair.

**Missing requested documents:** `docs/ui-framework-landscape.md` and
`docs/rune-framework-assessment.md` do not exist in `../scraplibrary/docs`; substituted by
`ui-stack.md` (measured comparison) and `rune-adoption.md` + `editor-surface-research.md` (portability
and GPUI/AccessKit). This is recorded rather than silently invented.

**How to re-verify this document.** Each `[VERIFIED]` line names its evidence. Each `[UNVERIFIED]`
line names the scaffold step that must discharge it. Each `[MEASURED]` number is quoted from the
document cited; if the rebuild wants its own numbers, V8 (§10) is where they go.

