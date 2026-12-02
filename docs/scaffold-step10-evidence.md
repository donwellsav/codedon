# Scaffold step 10 evidence — the agent stack: `codedon-agents`, `codedon-mcp`, `codedon-receipt` and contract revision 6

*Evidence record for scaffold step 10 (partial delivery, honestly scoped). Governing documents:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §6/§14 step 10 and
[`research/step-10-agent-stack.md`](research/step-10-agent-stack.md) (E118–E140). Commands below
were run on this Windows 11 host with Rust 1.99.0 on 2026-12-02.*

**Claim status legend.** `[VERIFIED]` = a command produced it. `[MEASURED]` = a number from this
machine with its command. `[NOT RUN]` = the gate exists but was not executed in this environment;
the missing piece is named. Nothing is described as measured that was not run.

**Delivery scope.** This record covers **two commits**. The first landed the three crates and
contract revision 6 (the crate layer). The second — the hand-off commit documented in **§13** —
mounts the engine routes, adds the receipts store, the MCP HTTP mount/verify, the terminal proxy
routes and the four `terminal_*` MCP tools (contract **revision 7**), builds the agent panel and its
Tauri commands, and closes the step-10 gate with real-binary engine tests and UI tests. §13 is the
current state; §9–§12 describe the crate-layer commit and are kept as the historical record, with
their open items marked closed in §13.7.

---

## 1. What landed

| area | files |
| --- | --- |
| workspace pins | `Cargo.toml` (agent-client-protocol 5.6.1 `process`; rmcp 3.12.0 `server`/`macros`/`schemars`/`transport-io`/`transport-streamable-http-server`; minisign 0.10.0; minisign-verify 0.3.0; base64 0.22.1; schemars 1.2.3; tokio `io-std`; tokio-util `compat`) |
| vocabulary | `crates/model/src/agent.rs` (policy, session state, sandbox tiers t0–t4, queue state/phase, normalised stop reasons) |
| wire contract | `crates/api/src/{agents,receipts,mcp}.rs`; `error.rs` (+32 codes); `routes.rs` (+32 routes, PATCH/DELETE); `contract.rs` revision 6; `contract/v1/**` (169 goldens) |
| agent machine | `crates/agents/src/**` (17 modules): capabilities, policy (18 cells + remembered kind), session machine, queue/outbox machine, transcript row mapping, event ring (2 000 × 64 KiB, 3-stage bound), JSONL, `fs/*` gate, adapter registry/detection, spawn guard, staged copies/probe/tier, observer seam, evidence draft, ACP runtime (`service.rs`), two fake-adapter binaries, 5-process integration suite |
| receipt engine | `crates/receipt/src/**`: receipt/1 model (deny_unknown_fields), the derived verdict (nine rules), admissibility undercutters, closed reason vocabulary, in-toto Statement v1 + DSSE PAE export, the VSA guard, minisign sign/verify behind the `sign` feature |
| MCP server | `crates/mcp/src/**`: `rmcp` handler + 17 declared tools, 3 static resources + 4 templates, 4 undeclared groups with reasons, fail-closed stdio binary, Streamable HTTP service factory, dual-era verify worker |
| gates | `tools/check_dag.py` (+3 crate rules), `THIRD_PARTY.md` regenerated |

**Counts in §1–§12 describe the crate-layer commit (contract revision 6: 66 route templates,
169 goldens, 17 MCP tools). The hand-off commit in §13 supersedes them: revision 7 has 71 route
templates, 182 goldens and 21 MCP tools, and every route is mounted.**

## 2. The ACP surface that is real

`crates/agents` speaks **ACP v1 only** through `agent-client-protocol 5.6.1`:
`Client.v1().on_receive_notification(..).on_receive_request(..)` over `ByteStreams` fed by a
process **we** spawn with `tokio::process::Command`, so the guard (Job Object / process group) owns
the child rather than the SDK. The advertised capability set is data
(`capabilities::AdvertisedCapabilities::step10`): fs read/write, plan, subagents, compaction,
notices, boolean config options; **not** `terminal`, `elicitation`, `auth.terminal` or `_meta`
extensions. Handlers implement `session/update` forwarding (verbatim), `session/request_permission`
(option chosen **by kind**, never by name/position), `fs/read_text_file`,
`fs/write_text_file`; everything else is the SDK's `-32601`.

The session machine implements `Starting → Idle ⇄ Prompting → Halted|Exited → Closed`, a 30-minute
turn clock setting, the pre-cancel guard, the three resume modes (`load`/`resume`/`replay`) as
request shapes, and the "never restart silently" rule.

**Tests, `[VERIFIED]`** (`cargo test -p codedon-agents`): **64 unit + 5 process-level integration**
tests, where the integration suite spawns the real `codedon-fake-acp` binary and asserts: a normal
turn produces `events.jsonl` and a settled turn; a permission card is answered and **recorded**
with policy hash + nonce; `fs/read_text_file` outside the root is refused by the gate over the
wire; a queued prompt drains after the turn; a v2-answering adapter is torn down as a start
failure. The 18-cell matrix, the 19th remembered-kind case, the queue rules (cap 50, request-id
dedupe, backoff 1/2/4…30 s, halt-on-failure, edit/remove/restore/reorder/clear, interrupted
`sending`) are table-driven unit tests.

`[MEASURED]` dependency/process cost: the fake adapter is spawned and torn down per integration
test; the five-process suite runs in **5.4 s** on this host. The engine binary cost of the new
tree is **not measured** (`[NOT RUN]`; the engine does not link the agent crate yet).

## 3. The queue/outbox semantics (as implemented and tested)

Pure machine in `crates/agents/src/queue.rs`, ported from opencode-rune's MIT `features/inbox`
machine (`commit 301cf1b`; see `THIRD_PARTY.md`): one queue per session; FIFO over `position`;
`sent` rows are history and are pruned before the cap applies; **50 unsent**; **32 000** chars
queued / **100 000** direct; **one attempt per `sending`**; a refusal settles `failed` **and halts**
the drain; retry is explicit and backs off 1, 2, 4 … 30 s (`next_attempt`, enforced on the retry
call, never a background loop); cancel halts without clearing; edit rewrites queued/failed rows in
place and keeps the drain halted until an explicit retry; reorder must be exactly the queued set;
`request_id` is the only idempotency in v1 and a `sending` row interrupted by a stop settles
`failed` with "retry it". Event payloads are bounded (200-char preview, 300-char error).

## 4. The `fs/*` gate

Implemented in `crates/agents/src/fs_gate.rs` and tested as a table: absolute → lexical → realpath
inside the session root; VCS internals, symlinks, escaping ancestors refused (`-31001`); credential
basenames/content refused via **`codedon-core::secret`** (`-31002`); binary/non-UTF-8 (`-31003`);
>1 MiB (`-31004`); not-found (`-32002`); the old `{"line":1}` precedence quirk is a golden; atomic
same-directory temp+fsync+rename preserves Unix mode. **19 gate tests** pass.

## 5. Sandbox: what can honestly be claimed (`t2`, corrected)

The probe (`sandbox::probe`) measures six rows: `stage_write` (allow), `outside_write_engine`
(deny), `outside_write_os` (record), `network` (record — **network is open**), `process_limit`,
`memory_limit`. The tier is derived from the applied guard, not configured. **Measured correction
to the research table:** `win32job 2.1.0` exposes kill-on-close and a working-set cap **only**;
process-count, job-memory and CPU limits are **not applicable** and are recorded in every session's
`limits.limitations` instead of being claimed. On this host the Windows Job Object **could not be
created** from the test process (a sandboxed parent): the guard records that verbatim and the
session degrades to **t1** (staged + `fs/*`), which the integration run demonstrates — so this
record does **not** claim t2 for this host. `t3`/`t4` are reported `available:false` with reasons.

## 6. Receipts

`codedon-receipt` (pure, default features) implements receipt/1, the nine-rule derivation, the
undercutter set, the closed reason vocabulary, in-toto Statement v1 + DSSE PAE (byte-golden) and
the VSA guard ("PASSED" only when the derived state is `verified`). `minisign` sign/verify is the
opt-in `sign` feature (`cargo test -p codedon-receipt --features sign`: 22 tests, including a
tamper-detection round trip). The engine's receipt routes, store and UI do not land here; the
crate's `tests_support` fixture and `TurnEvidence` data shape are the hand-off inputs.

## 7. MCP: what is declared, what is refused, and what is not wired

`rmcp 3.12` owns both eras and both transports. **17 tools are declared** and digest-pinned
(`server::TOOL_NAMES`, `tool_surface_digest`): workspace list/get/register; files
list/stat/read/search/replace (dry-run default); agents sessions/prompt/cancel/queue; receipt
list/create/verify/export; doctor. **Deliberately not declared**, with the reason in
`server::UNDECLARED`: `terminal_*` (the engine has no terminal routes; step 9's terminal surface is
shell IPC, so a tool could not honour the call), `git_*` (the step-5b job runner does not exist),
`tasks/*` (extension not declared), `resources/subscribe`/`subscriptions/listen` (the event bus is
workspace-level). `POST /v1/mcp/verify`'s worker (`verify::verify_stdio`) spawns the real binary and
probes legacy `initialize` **and** modern `server/discover`, reporting counts + digest + latency;
it is **tested only for the fail-closed path** here (`[NOT RUN]` against a live engine, because the
engine mount is not landed).

`[VERIFIED]` `cargo test -p codedon-mcp`: 8 tests (tool digest stability, capability advertisement,
URL/error parsing, fail-closed startup).

## 8. Contract revision 6

`contract/v1/VERSION`: `schema_revision=6`,
`schema_digest=fnv1a128:0e322ccbe3e0db334673a664370be9df`. **169 golden cases** (was 117; +52
types), **66 route templates** (was 34; +23 agents, +6 receipts, +3 mcp), +32 error codes.
`[VERIFIED]` `cargo test -p codedon-api`: 53 lib + 8 contract tests, including the gate (`bless`
output reproduced by `goldens_are_current`). The CHANGELOG documents revision 6.

**Known contract debt:** the 32 new routes are declared but **not mounted by the engine** in this
commit. That is a real lie in the contract's "the engine mounts exactly these routes" promise and
is the first item of the hand-off below; it must not be released.

## 9. Gate status

| gate | result |
| --- | --- |
| G10-1 fake adapter is a real process | **met** for the crate: workspace-member binary, spawned by the real ACP client in 5 integration tests |
| G10-2 handshake/version | **met**: capability set pinned in `capabilities` tests; v2 answer → `agent_protocol_mismatch` start failure |
| G10-3 session machine | **met** at crate level (state/restart/pre-cancel/dead-adapter tests); engine socket test not landed |
| G10-4 19-case matrix | **met** (18-cell table + remembered kind + option-by-kind + empty options) |
| G10-5 `fs/*` gate | **met** (table incl. precedence quirk, atomic write, binary/oversize/secret) |
| G10-6 queue state machine | **met** at crate level (all numbered rules); "driven over the real API" **not yet** (engine routes absent) |
| G10-7 ring + JSONL | **met** (2 000/64 KiB three-stage bound tests, gap/meta, durable append) |
| G10-8 E2E + resume | **partly**: E2E turn + `events.jsonl` met; resume request shapes compile; load/resume tests against the fake **not run** |
| G10-9 registry/detection | **met** at crate level (four adapters, missing rows, explicit-PATH detection, no guessed version); `version_timeout` path covered by the probe timeout code but the timeout test is not run |
| G10-10/11 MCP dual-era + HTTP | **not run** (mount not landed); rmcp supplies the era machinery by construction |
| G10-12 tool surface contract | **partly**: 17 tools + digest + annotations semantics in code; dual-era `tools/list` golden not run |
| G10-13 refusals/non-widening | **declared** (UNDECLARED list); route-level tests not run |
| G10-14 sandbox honesty | **met** (probe rows, derived tier, t3/t4 unavailable with reasons, degraded t1 recorded) |
| G10-15 opt-in real adapter | **not run** (credential/network environment; `[NOT RUN]`) |
| G10-16 determinism/hygiene | fmt + DAG + clippy `-D warnings` (for the five touched crates) green; workspace tests green after one expected update (`contract revision 5 → 6` guard in `engine/tests/core.rs`, re-run: 10 passed); `cargo deny` not run (`[NOT RUN]`) |

## 10. Limits (each named, none hidden)

1. **Engine integration is not in this commit.** No `/v1/agents/*`, `/v1/receipts/*`, `/v1/mcp`
   handler exists, so the contract's routes and the UI have nothing to call yet. The crate APIs
   (`AgentService`, `ReceiptService` design, `codedon_mcp::http_service`, `verify_stdio`) are the
   hand-off inputs.
2. **The agent panel is not built.** No Tauri command, no React component, no Vitest/Playwright
   case. Research §9's view-model (closed row kinds, seq dedupe, permission-card keyboard
   isolation, queue strip) is unimplemented.
3. **`terminal_*` MCP tools are not declared.** The engine has no terminal routes; step 9's
   terminal surface is the shell's IPC to `codedon-terminald`. Wiring them requires engine
   terminal routes over `codedon-terminal`, not a tool-side bypass.
4. **Job Objects were unavailable in this test process**; every session records the limitation and
   runs at t1. The t2 claim is therefore measured as "not achieved on this host", not assumed.
5. **The fake adapter is hand-rolled NDJSON**, not built on the SDK's `Agent` role (research E138
   preferred the SDK agent). It is a genuinely different implementation, which the wire tests
   value, but it is not the SDK-conformant double the research intended.
6. **`cargo deny` and the licence gate were not run** in this session; `THIRD_PARTY.md` was
   regenerated from the real `Cargo.lock` (`cargo metadata`), so the rows are accurate, but the
   gate command itself is `[NOT RUN]`.
7. **macOS was not run** (no Mac in this environment).
8. **`subagent_update` handling** is mapped in `transcript`/ring forwarding but no child-capsule
   UI exists (follows from limit 2).

## 11. Hand-off for the remaining step-10 work

Write scopes, in order:

1. **Engine agent routes** — **done in §13.1** (`crates/engine/src/http/agents.rs` and
   `crates/engine/src/agents.rs`: the runtime, the observer that persists
   `Write::UpsertAgentSession/Turn/EnqueueAgentQueueItem/AppendAudit` and publishes the `agent.*`
   events, and all 23 routes).
2. **Receipt routes/store** — **done in §13.2** (`crates/engine/src/receipts.rs`: the file store,
   the index write, T4-only creation, verify/export/sign).
3. **MCP mount** — **done in §13.3** (`crates/engine/src/http/mcp.rs`: the rmcp Streamable HTTP
   service inside the authenticated router, the status row and the measured verify worker).
4. **UI** — **done in §13.4** (`apps/codedon/src/lib/agent/**`, `src/components/agent/**`, the 30
   Tauri commands; the queue strip mutates through the engine routes, never locally).
5. **Engine socket tests** — **done in §13.5** (`crates/engine/tests/agents.rs`, 11 tests).
6. **Terminal MCP tools** — **done in §13.6** (five engine proxy routes + the four declared
   tools; 21 total).
7. **Gates** — **done except the named open items** in §13.8: fmt/clippy/tests/DAG/deny/licence/
   THIRD_PARTY and the UI suite were run; the opt-in real-adapter job and macOS remain
   `[NOT RUN]` (they need credentials/network and a Mac).

## 12. Commands run (this session)

```pwsh
cargo test -p codedon-receipt                     # 21 passed
cargo test -p codedon-receipt --features sign     # 22 passed
cargo test -p codedon-agents                      # 64 unit + 5 integration passed
cargo test -p codedon-mcp                         # 8 passed
cargo test -p codedon-api                         # 53 lib + 8 contract passed (169 goldens)
cargo test -p codedon-model                       # agent vocabulary tests included
python tools/check_dag.py --cargo <cargo>         # 12 crates, every edge down
python tools/gen_third_party.py --write           # THIRD_PARTY.md regenerated
cargo fmt --all
cargo clippy -p <five touched crates> --all-targets -- -D warnings   # clean
cargo test --workspace --locked                   # all suites green except one stale
                                                  # `schema_revision == 5` guard, updated to 6 and
                                                  # re-run green (`cargo test -p codedond --test core`)
```


---

## 13. Hand-off completion (the second step-10 commit)

*Commands in this section were run on this Windows 11 host with Rust 1.99.0 and Node 26.13.0 on
2026-12-02. `[VERIFIED]` = a command produced it; `[MEASURED]` = a number from this host with its
command; `[NOT RUN]` = the gate exists but was not executed here, with the missing piece named.*

### 13.1 Engine routes mounted (23 agents + 6 receipts + 3 MCP + 5 terminal)

`crates/engine/src/{agents,receipts}.rs` and `crates/engine/src/http/{agents,receipts,mcp,terminal}.rs`
are the composition layer. `AppState` gained the `AgentService` runtime, the receipt store and the
MCP mount; `build_router` mounts every contract route inside the existing host/token/contract/CSRF
stack.

- **Agent observer** (`crates/engine/src/agents.rs`): every durable fact the machine observes is
  drained in order by one task: sessions → `UpsertAgentSession`, turns → `UpsertAgentTurn`, queue
  rows (first sight) → `EnqueueAgentQueueItem`, permission decisions → `AppendAudit`
  (`kind:"agent.permission"`, policy SHA-256 + engine nonce), and every transcript event is mirrored
  onto the closed `agent.*` SSE family (`agent.started`/`agent.event`/`agent.finished`). The queue
  insert is the storage schema's only queue write (no update form), so the durable row records the
  bounded preview **as first queued**; the live queue is engine memory. Stated, not hidden.
- **SSE**: the observer publishes through `coredon-core`'s event bus; the panel reads the cursor
  route and uses the event only as a wake-up. No second event vocabulary was added.
- **Start mapping**: the engine resolves the workspace (trust is required before any spawn), creates
  the staged copy (`<data>/stages/<id>/tree`), maps the three resume modes, and **refuses `replay`**
  (`agent_load_unsupported`): the engine never stores prompt text (turn rows keep a SHA-256), so an
  empty replay preamble would be a lie.
- **Error mapping**: one exhaustive function maps the machine's 26-way `AgentErrorCode` onto the
  closed wire vocabulary.
- `[VERIFIED]` the route table and the handlers: every handler has a unit test asserting its path is
  in `codedon_api::ROUTES`; the real-binary suite below drives all families.

### 13.2 Receipts: file store, derived verdict, fail-closed signing

`crates/engine/src/receipts.rs` stores one receipt/1 document per file under
`<data>/receipts/<rcpt…>.json` and writes `UpsertReceiptIndex`. Creation is **T4 only**: it fetches
the session's most recent settled turn (`AgentService::turn_evidence`), refuses a mismatched
`turn`, carries the turn's limitation sentence into `limitations`, and derives the verdict; a
behavioural claim with one agent turn is capped (`partial`/`unverified`), which the test asserts is
**not** `verified`. Verify re-derives and reports `matches_stored` (a mismatch is a result, not an
error); export emits in-toto Statement v1 + DSSE (VSA only when verified); sign runs minisign on the
stored bytes and then verifies its own output. A missing key file is `422 receipt_malformed`
(`[VERIFIED]` in the test), never a silently unsigned success.

### 13.3 MCP mount and the measured verify row

`crates/engine/src/http/mcp.rs` mounts `codedon_mcp::http_service(client, cancel)` on
`POST /v1/mcp` **inside** the authenticated router (the rmcp service is adapted to axum's body in the
handler; `codedon-mcp` owns the transport type alias). `GET /v1/mcp` is the status row; a real MCP
client must send the bearer token **and** `x-codedon-contract: v1` — the mount is behind the same
guards as every other route, so a missing token is `401` before any MCP byte is read
(`[VERIFIED]`). `POST /v1/mcp/verify` spawns the **real** `codedon-mcp` binary with
`CODEDON_ENGINE_URL`/`CODEDON_ENGINE_TOKEN` (path: `CODEDON_MCP_BIN`, sibling of `codedond`, PATH) and
round-trips both eras; in the engine test it returns 21 tools, a digest, both resource counts and a
measured latency.

### 13.4 The agent panel and its command layer

Contract revision 7 also added `AgentPermissionsResponse` (the pending list had no response type).

- **Tauri** (`apps/codedon/src-tauri/src/commands/agents.rs`): 30 thin proxies (agent sessions,
  registry/probe/tiers/limits, prompts/cancel/events, queue CRUD/reorder/retry/clear, permissions,
  diff/apply/discard, receipts list/create/get/verify/export, MCP status/verify). The allowlist, the
  generated `commands.json`, the capability file and `tests/bindings.rs` all agree (`[VERIFIED]` by
  the bindings gate).
- **React** (`apps/codedon/src/lib/agent/{wire,panelModel}.ts`,
  `src/components/agent/AgentPanel.tsx`): the panel from research §9. The view-model is pure and
  tested: the closed row-kind set (every known `sessionUpdate`, unknown → counted), seq
  dedupe/sort, gap reset, tool-card correlation by `toolCallId` with a final status that never moves
  back, plan replacement, the 400-row/24 000-char caps, the permission card's option-by-kind
  decisions (always-allow withheld for `full`, read-only explanation), queue actions, the measured
  tier badge and the persistent sandbox banner. The panel polls `/events?since=` at 1.2 s, keeps only
  the applied cursor and mutates through the command layer.
- **A11y**: transcript is a labelled `log`; permission cards are a focus-trapped modal `Dialog`
  (A/Shift+A/D/Esc, capture-phase so the trapped focus still receives the matrix); the axe scan is
  part of the Playwright suite.

### 13.5 Real-binary engine tests: 11 passed

`crates/engine/tests/agents.rs` spawns the compiled `codedond` and the real `codedon-fake-acp`
binary selected through `harnesses.json` (so the registry/detection path is exercised). It proves:

| test | what it proves |
| --- | --- |
| turn + transcript + SQLite + SSE | `session/update`/turn rows, `agent_sessions`/`agent_turns` rows, `agent.event` on `/v1/events/replay` |
| permission card | list/answer over the routes, audit row with 64-hex policy digest + `nonce-`; a second inside-location card reports `inside_cwd:true` and records a deny |
| queue drain | a queued prompt drains after the held turn; `?since=` cursor works |
| queue mutations | `PATCH`/reorder/`DELETE` row/`DELETE` queue/cancel/close through the routes |
| staged diff/apply | the staged copy's changed path, apply into the trusted root |
| protocol mismatch | `502 agent_session_failed` (the adapter answering v2 never yields a half-open session) |
| resume | `resume.mode=load` reaches the adapter; `resume_mode:"load"` on the row |
| receipts | create → list → get → verify (`matches_stored:true`) → export (Statement + DSSE, no VSA for `partial`); signing with a missing key is `422 receipt_malformed` |
| MCP | status tools=21 + digest + refusals, dual-era verify (21 tools, latency), no-token `401` |
| terminal | without a daemon: list `503 unavailable`, invalid id `400`, close `503` (honest, no fabrication) |
| sandbox honesty | `t2` only when `process_limits` was actually applied; `t1` states "no OS process limits"; t3/t4 `available:false` with reasons |

`[MEASURED]` all 11 pass in **0.87 s** after the binaries are built (`cargo test -p codedond --test
agents`). Full workspace run see §13.8.

### 13.6 Terminal proxy routes and the four terminal MCP tools

Contract revision 7 adds 5 routes (`GET /v1/terminal/sessions`,
`GET …/{id}/screen`, `POST …/{id}/input`, `POST …/{id}/wait`, `DELETE …/{id}`) implemented in
`crates/engine/src/http/terminal.rs` over `codedon-terminal`'s `ControlClient` — the same client the
shell uses, on the blocking pool, with a `wait` capped at 25 s (below the engine's 30 s request
deadline). The honesty rules are the crate's: `input_accepted` is not "turn started"; a timeout is
`satisfied:false`; `send` defaults to the confirmation-menu guard.

`codedon-mcp` now declares **21 tools** (17 + `terminal_list/read/send/wait`), digest-pinned and
documented; the `terminal_*` entry moved out of `UNDECLARED`. `INSTRUCTIONS_VERSION` is
`codedon-mcp/2` (a tool-surface change bumps it). The four tools call the new engine routes only —
no tool-side daemon bypass.

### 13.7 Bugs the hand-off found (fixed here)

These were real defects, not polish; they are listed because the evidence is the record:

1. **The engine exited after 3 s.** `serve.rs` wrapped the **whole** server future in
   `timeout(shutdown_deadline, …)`, so a 3 s deadline ended every engine that had no shutdown
   request. Earlier gates passed only because each test finished first. Fixed: the deadline now
   bounds the **graceful drain** (the server future is polled by `select!` and only the drain is
   timed).
2. **Adapters inherited the engine's cwd.** `spawn` never set `current_dir`, so a tool's relative
   paths and the permission policy's inside-cwd cell were evaluated against the wrong directory.
   Fixed (`spawn_in` with the session cwd).
3. **Inside-cwd was always false on Windows.** `std::fs::canonicalize` returns a `\\?\` verbatim
   path; it was compared against the un-canonicalised session cwd, and permission locations often
   name a file that does not exist yet. Fixed: canonicalise the cwd and, for a missing leaf,
   canonicalise the parent.
4. **The fake adapter's permission request named no location**, so the inside-cwd path was never
   exercised. Fixed in the fake (it now names the location in `toolCall`), and the crate test was
   corrected to the matrix's real Prompt cell (`write` **outside** the folder; `write` inside is an
   Allow cell and must not ask).
5. **Observed transcript events had no session id**, so an SSE mirror could not attribute them.
   `AgentObserved::Event` now carries a `SessionEvent { session, event }`.

### 13.8 Gate status for this commit

| gate | result |
| --- | --- |
| G10-3 session machine over the wire | **met**: 11 real-binary tests (turn/permission/queue/resume/diff/apply) |
| G10-6 queue driven over the API | **met**: drain + all mutation routes |
| G10-7 ring + JSONL | **met** (crate tests) and read over `?since=` |
| G10-8 E2E + resume | **met** for the fake adapter (`load`); a real adapter is `[NOT RUN]` |
| G10-10/11 MCP dual-era + HTTP | **met**: mount behind the guards, 401 without token, verify spawns the real binary and reports both eras |
| G10-12 tool surface contract | **met**: 21 tools, digest-pinned; verify reports the same count |
| G10-13 refusals/non-widening | **met**: `git_*`/`tasks/*`/subscriptions stay undeclared with reasons; reply is `-32601` by rmcp; MCP cannot answer a permission (no such tool) |
| G10-14 sandbox honesty | **met**: probe rows + derived tier; t2 only when measured; t1 limitation sentence tested; t3/t4 unavailable with reasons |
| G10-15 opt-in real adapter | **`[NOT RUN]`** — needs a credential/network environment; the fake adapter is a wire double and no assertion claims a model turn |
| UI: Vitest | **`[VERIFIED]`** 151 tests (19 view-model + 8 panel component new) |
| UI: Playwright aria/axe | **`[VERIFIED]`** 4/4 agent tests on Chromium, including an axe WCAG A/AA scan (chromium is the WebView2 proxy; the macOS WebKit half was `[NOT RUN]`) |
| fmt / clippy `-D warnings` | **`[VERIFIED]`** for the workspace (`cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`) |
| `cargo test --workspace --locked` | **`[VERIFIED]`** (see §13.9) |
| `cargo deny` | **`[VERIFIED]`** (see §13.9) |
| licence gate | **`[VERIFIED]`** (`tools/check-licence-gate.ps1`) |
| DAG gate | **`[VERIFIED]`** 12 crates; the engine's new edges (`agents`, `receipt`, `mcp`, `terminal`) are declared in `tools/check_dag.py` |
| THIRD_PARTY.md | **`[VERIFIED]`** regenerated from `cargo metadata` |
| macOS | **`[NOT RUN]`** (no Mac in this environment) |

Two `clippy::result_large_err` allowances were needed for **pre-existing** code (`LspError` and the
engine's `ServiceError` that carries it); boxing either would ripple through every LSP call and route
handler. Both are crate-level allowances with the reason in the source, not silent rewrites.

### 13.9 Commands run (hand-off commit)

```pwsh
# contract revision 7 (terminal routes + AgentPermissionsResponse), 182 goldens
cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
cargo test -p codedon-api                              # 56 lib + 8 contract passed

# engine mount + real-binary agent gate
cargo check -p codedond --all-targets
cargo build --workspace --bins
cargo test -p codedond --test agents                   # 11 passed
cargo test --workspace --locked                        # every suite green

# UI
pnpm typecheck && pnpm lint && pnpm fmt:check
pnpm vitest run                                        # 151 passed (16 files)
pnpm exec playwright test e2e/agent.spec.ts --project=chromium   # 4 passed (axe included)

# shell (separate cargo workspace)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --features custom-protocol
                                                       # allowlist/capability/bindings drift green

# repository gates
python tools/check_dag.py --cargo <cargo>               # 12 crates, every edge down
python tools/gen_third_party.py --cargo <cargo> --write
cargo deny check
pwsh -NoProfile -File tools/check-licence-gate.ps1
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

### 13.10 What remains open after this commit

1. **The opt-in real adapter run** (G10-15) — a credential/network environment; the fake adapter is a
   wire double and the panel's text says so, but no real model turn has been recorded here.
2. **macOS** — the FSEvents/process-group half of the sandbox story and the WebKit Playwright
   project were not run on this host.
3. **Durable queue rows are an insertion log.** The storage schema has no queue-row update, so a
   restart sees each row as first queued; the live queue is memory. Fixing this is a schema change
   (a `Write::UpdateAgentQueueItem` + migration, contract-neutral) recorded as a follow-up, not
   hidden.
4. **The panel polls at 1.2 s** rather than consuming the SSE wake-up; the event family is wired and
   measured, the push path is an optimisation.
5. **Harness install** (`agent_*` install routes are declared in the contract but the engine's
  handlers answer `unknown_adapter`/policy refusals; the registry's `install_hint` is shown instead
   of an npm install action). This is the research's deliberate step-10 scope.
