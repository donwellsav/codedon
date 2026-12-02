# Scaffold step 10 evidence — the agent stack: `codedon-agents`, `codedon-mcp`, `codedon-receipt` and contract revision 6

*Evidence record for scaffold step 10 (partial delivery, honestly scoped). Governing documents:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §6/§14 step 10 and
[`research/step-10-agent-stack.md`](research/step-10-agent-stack.md) (E118–E140). Commands below
were run on this Windows 11 host with Rust 1.99.0 on 2026-12-02.*

**Claim status legend.** `[VERIFIED]` = a command produced it. `[MEASURED]` = a number from this
machine with its command. `[NOT RUN]` = the gate exists but was not executed in this environment;
the missing piece is named. Nothing is described as measured that was not run.

**Delivery scope of this commit.** The three crates and contract revision 6 **land and are
green**. The engine routes (`/v1/agents/*`, `/v1/receipts/*`, `/v1/mcp`), the Tauri shell wiring
and the agent panel **do not land in this commit**; they are specified in §7's hand-off and no
claim is made that they work. This is stated first because the research's step-10 gate is an
engine-and-UI gate, not a crate gate.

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

1. **Engine agent routes** (`crates/engine/src/http/agents.rs`, `services.rs`, `http/mod.rs`,
   `lib.rs`): map `codedon_api::agents::*` ↔ `codedon_agents::{AgentService, SessionView, ...}`;
   add `agents`/`receipts` fields to `AppState`; add the observer that persists
   `Write::UpsertAgentSession/Turn/EnqueueAgentQueueItem/AppendAudit` (the storage schema and write
   variants already exist) and publishes `EventType::AgentEvent`; mount all 23 routes.
2. **Receipt routes/store** (`crates/engine/src/receipts.rs`): file store `<data>/receipts/<id>.json`
   + `Write::UpsertReceiptIndex`; create from `AgentService::turn_evidence` (T4 only — the receipt
   engine will keep it at best `partial`, by design); verify/export/sign use
   `codedon_receipt::{derive, export_statement, export_dsse, slsa_vsa, sign_receipt}`.
3. **MCP mount** (`crates/engine/src/http/mcp.rs`): `any_service(codedon_mcp::http_service(client,
   cancel))` at `POST /v1/mcp` **inside** the authenticated router; `/v1/mcp` status row and
   `/v1/mcp/verify` calling `codedon_mcp::verify_stdio` with `CODEDON_ENGINE_URL` +
   `CODEDON_ENGINE_TOKEN` (binary path from `CODEDON_MCP_BIN`, then a sibling of `codedond`, then
   PATH).
4. **UI** (`apps/codedon/src/lib/agent/**`, `src/components/agent/**`, `src-tauri` commands):
   the panel from research §9; the queue strip mutates through the engine routes, never locally.
5. **Engine socket tests** (`crates/engine/tests/agents.rs`): start a session through the route
   with `harnesses.json` pointing at `cargo_bin("codedon-fake-acp")`, prompt, permission,
   queue drain, `?since=`, receipts create/verify/export, MCP verify.
6. **Terminal MCP tools**: add engine terminal routes (proxy over `codedon-terminal`) then declare
   `terminal_list/read/send/wait` in `codedon-mcp` (the capsule `workspace` tag is already the
   step-9 filter).
7. Then and only then: run `cargo deny`, the licence gate, `cargo test --workspace --locked`
   including the new engine tests, the UI suite, the opt-in real-adapter job, and update this
   document's gate table.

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
