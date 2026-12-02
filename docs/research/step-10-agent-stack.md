# Step 10 stack research — `codedon-agents`, `codedon-mcp`, agent receipts and the agent surface

*Research record. Written 2026-12-02. Scope: **scaffold step 10** — the ACP client and session machine,
the prompt queue/outbox, the permission policy and `fs/*` gate, the adapter registry, the event ring and
JSONL transcript, the dual-era MCP server (`codedon-mcp`, stdio + Streamable HTTP), the sandbox tier the
step can honestly claim, the receipt evidence that agent turns produce, and the agent UI view-model that
consumes all of it.*

Requirements are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §6 (A1–A8, the
session model, queue, permissions and containment, MCP surface), §2.6 (workspace tenancy), §7.2–§7.5
(computer-use tool contract and safety tiers, for the receipt mapping), §8.2/§8.5/§8.6 (the queue table,
session logs, receipts), §10 V1–V8 (testing and gates), §12/§12.3 (licence and dependency policy), §14
step 10 (its gate is the baseline this document makes measurable), and Phase 2's "receipts wired to real
evidence sources". Prior art is read-only in `D:\ai projects\storytold\_research\codedon\docs\`
(`rust-engine.md`, `rust-acp-plan.md`, `agents.md`, `sandbox.md`, `mcp-server.md`, `receipt-design.md`,
`opencode-rune-generalization.md`, `gpui.md`) and `D:\ai projects\storytold\scraplibrary\docs\`
(`agents.md`, `opencode-rune-generalization.md`, `receipt-design.md`, `terminald.md`).

**This document changes no application code.** It is a decision input: exact pins, the protocol surface
as it exists on 2026-12-02, the state machines and schema the new crates must have, the rejected
alternatives with reasons, the measurable gate (G10-*), risks with falsifiers, and proposed edits to the
governing documents (§15, proposed — **not applied**).

It continues the finding numbering: step 3 E1–E15, step 4 E16–E25, step 5 E26–E40, step 6 E41–E56,
step 7 E57–E74, step 8 E75–E97, step 9 E98–E117. **This record's findings are E118–E140.**

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata, a package's own declarations/source or a doc page, and the check is named;
`[MEASURED]` = a number produced on this machine, quoted with the command and the inputs;
`[PAIR]` = read from a first- or third-party source document, cited;
`[INFERENCE]` = engineering judgement from the evidence above, not observed;
`[PLANNED]` = decided but not yet true of any code;
`[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`; "the step-8
record" means [`step-8-index-lsp-dap.md`](step-8-index-lsp-dap.md); "the step-9 record" means
[`step-9-terminal-stack.md`](step-9-terminal-stack.md); "the old engine" means the previous
implementation's Rust ACP work described in `_research/codedon/docs/rust-acp-plan.md` §1 and
`rust-engine.md`; "this §n.m" means this document. A version in backticks with `=` is an exact pin.

**Where the repository actually is (2026-12-02).** `git log` head is `24fd5bf docs: research the
step-9 terminal stack`; the last scaffold commit is `c484050 scaffold step 8: codedon-index,
codedon-lsp and contract revision 5`. `crates/` holds `model`, `api`, `core`, `document`, `engine`,
`index`, `lsp`, `storage`; `apps/codedon/` is the Tauri 2.13 shell with the React 19.3.1 UI (step 6)
and CodeMirror 6 (step 7). **Step 9 is landing in the working tree while this research runs**:
`vendor/` and `crates/terminal/` (manifest + `caps.rs`/`frame.rs`/`lib.rs`) are untracked, the workspace
`members` list does not include `crates/terminal` yet, `contract/v1/VERSION` still says
`schema_revision=5`, and `crates/model/src/{id,lib}.rs` are modified. So:

- `codedon-agents`, `codedon-mcp` and `codedon-receipt` do **not** exist; nothing here is constrained by
  their code, and every pin is additive;
- **step 9 is a hard dependency of this step**, not a parallel stream: the four `terminal_*` MCP tools
  read `codedon-terminald` sessions through `crates/terminal`, and step 9's hand-off (§12 of that record)
  explicitly assigns the `terminal_*` tool contract to step 10;
- contract **revision 5** is committed (step 8). Step 9 lands terminal routes/events and therefore takes
  **revision 6**; this step's wire additions are **revision 7**. The real number is read from
  `contract/v1/VERSION` at write time — if step 9 lands without a bump, agents/MCP is revision 6;
- `crates/model/src/event.rs` already owns the closed `EventType` with `AgentStarted`/`AgentEvent`/
  `AgentFinished` and an `AgentEventPayload { session, workspace, method: String, summary }` whose
  comment ("ACP's method vocabulary is owned by the protocol, not by this contract") is the design
  constraint this step must keep: **the adapter's vocabulary stays a string; the event type stays
  closed** (verified by reading the file).

---

## 0. The stack in one page

Versions verified **2026-12-02** against the crates.io/npm registries and the packages' own sources
(§17) unless marked *measured*.

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| ACP protocol | **ACP v1 (stable)** — wire `protocolVersion: 1`; v2 is Preview and **not spoken** | v1 types: `agent-client-protocol-schema =1.22.0`; v2 JSON Schema: `2.0.0-beta.1` | — | every shipping adapter (claude-code-acp 0.16.2, codex-acp 0.16.0) predates v2's 2026-11-20 Preview; v1 is what a client can actually drive (E119) |
| ACP client | **`agent-client-protocol` (official Rust SDK)** — `Client.v1()`, `AcpAgent` transport, typed handlers | `=5.6.1` | Apache-2.0 | 2.84 M recent downloads, released weekly, has the whole v1 surface typed and a stdio child transport with process-group kill; the hand-rolled NDJSON client the old engine proved is now the *less* honest option (E118/E125) |
| ACP framing | **the SDK's `ByteStreams`/`AcpAgent`** (newline-delimited JSON, one message per line) | inside the SDK | — | ACP's stdio transport is NDJSON by spec; the SDK's transport is the only implementation that gets the malformed-frame/batch/EOF rules right (E118) |
| ACP process supervision | SDK spawn + **`win32job =2.1.0`** (Windows Job Object) / **`rustix =1.1.6`** (`process` feature) | already pinned at step 8 | MIT OR Apache-2.0 / MIT arm | the SDK kills the *process* on Windows, not the tree; npm `.cmd` shims spawn grandchildren, so the Job Object stays (E125) |
| queue/outbox | **first-party engine state machine** (adapting opencode-rune's `features/inbox`, MIT, commit `301cf1b`) in **its own SQLite table** | — | MIT OR Apache-2.0 + attribution | the upstream crate is welded to `rune`/`opencode-ui`; the *machine* is portable, the crate is not (E133/E134) |
| MCP server | **`rmcp` (official Rust SDK)**, one process, both eras | `=3.12.0` | Apache-2.0 | implements `2026-07-28` **and** `2025-11-25`+ from one server: `server/discover`, legacy `initialize`, stateless Streamable HTTP, caching hints, `Mcp-*` headers, tasks; the old hand-rolled dual-era server is obsolete (E126/E127) |
| MCP transports | `transport-io` (stdio `codedon-mcp`) + `transport-streamable-http-server` (engine `/v1/mcp`) | inside rmcp | — | one implementation, two transports, exactly §6.7 |
| MCP auth | **the engine's existing bearer token + Host/Origin middleware**; rmcp's `auth` (OAuth 2.1) **not enabled** | step-3 middleware | — | a loopback server with a 0600 token file is the threat model; OAuth to yourself is a `reqwest`+`oauth2` dependency for nothing (E128) |
| sandbox tier for this step | **staged copy + engine `fs/*` gate + Job Object process limits**; **network open, stated** | — | — | `unsafe_code = "forbid"` in `[workspace.lints]` and `forbid` cannot be overridden: AppContainer needs FFI, so it is an out-of-workspace helper/step-12 artifact, not step-10 code (E130/E131) |
| macOS sandbox | `sandbox-exec` profile **probed at runtime**, labelled; fallback is staged + limits | OS-provided | — | deprecated but present; the app may only claim what its probe measures (E132) |
| receipts | **`codedon-receipt`** receipt/1 + verdict engine (first party) + **`minisign`** signature + hand-rolled **in-toto Statement v1 / DSSE** export | `minisign =0.10.0`, `minisign-verify =0.3.0` | MIT | the only honest local claim is "this tool authored this record and the verdict was derived from these hashes"; Sigstore needs network/OIDC/TUF and buys transparency the app cannot verify offline (E135) |
| agent UI | **React 19.3.1 + `react-aria-components` 1.22.1 + `@tanstack/react-virtual` 3.14.31** (step-6 pins, unchanged) | already pinned | MIT / Apache-2.0 / MIT | the panel is a view-model problem, not a framework problem; the old GPUI panel's rules port 1:1 (E137) |
| test doubles | **`--fake-acp` built with the SDK's `Agent` role** + **`--fake-acp-raw`** a hand-rolled NDJSON peer for wire goldens | new (first party) | MIT OR Apache-2.0 | a conformant fake proves the client, a deliberately broken fake proves the parser; `Channel::duplex()` is unit-test only (E138) |
| real-adapter job | **opt-in**: `dsh --profile acp` (0.2.2-rc.5), `claude-code-acp@0.16.2`, `codex-acp@0.16.0`, `opencode acp` | as named | MIT / Apache-2.0 / MIT | DSH is a *cross-implementation* conformance peer (different SDK generation: TS 1.4.0 vs Rust 5.6.1), and it may fail for credentials — reported, never faked (E139/E140) |

**The ten findings that change decisions rather than confirm them** (detail in the named section):

1. **ACP has an official Rust SDK, and it is the whole client** — `agent-client-protocol 5.6.1`
   (Apache-2.0, MSRV 1.88, edition 2024) ships roles for Client/Agent/Proxy/Conductor, typed handlers,
   high-level `build_session*`/`load_session*`/`resume_session*` APIs, and `AcpAgent`, a stdio child
   transport that drains, closes stdin, waits 1 s, then `SIGTERM`s the process group and `SIGKILL`s
   after 2 s. The old engine's hand-rolled line client (a reader thread, a pending map, a write lock —
   `rust-acp-plan.md` §1.1, whose Rust re-implementation it estimated at ~1.5 kLOC, §1.17) was right in
   2025 and is the wrong default now (§3.1, E118).
2. **ACP is two protocols.** v1 is stable (its types are `agent-client-protocol-schema 1.22.0`); **v2 is
   Preview** since 2026-11-20 (JSON Schema package `2.0.0-beta.1`, SDK feature `unstable_protocol_v2`).
   The Rust SDK types them as `Client.v1()` / `Client.v2()`.
   Every shipping adapter predates v2 — so step 10 speaks **v1 only** and does not compile the v2
   feature (§3.1, E119).
3. **The client capability surface is now much larger than `fs` read/write**: `auth.terminal`,
   `fs.readTextFile`/`writeTextFile`, `terminal` (five `terminal/*` methods), `elicitation`,
   `plan`, `session.configOptions.boolean`, `session.compaction`, `session.notices`, `subagents`.
   Omission means "unsupported", so the advertised set is a promise. Step 10 advertises
   **fs read/write + subagents + plan + notices + compaction**, and **not** `terminal`, not
   `elicitation`, not `auth.terminal` (§3.4, E120).
4. **Subagents are now a protocol fact, not an inference.** `subagent_update` + `session_message` are
   stable in v1 (the `unstable_subagents` feature was removed in schema 1.20) and gated by the client's
   `subagents` capability. §6.8's A4 ("show child activity only when a backend reports it") can finally
   be implemented from the wire (§3.4, E121).
5. **Cancellation is protocol-specified and has four moving parts**: `session/cancel` (foreground work →
   an `idle` update with `stopReason: "cancelled"` *before* new foreground work), `$/cancel_request` for
   held prompts/permissions/elicitations, `-32800` for prompts dropped before insertion, and
   `Responder::cancellation` in the SDK. The old pre-cancel flag check is still the right guard for v1,
   but the SDK now gives it a home (§3.5, E122).
6. **Queueing is not ACP's job in v1.** A prompt is one per turn; a second `session/prompt` while a turn
   runs is the *agent's* choice (v2 explicitly holds prompts; v1 does not). So `codedon-agents` owns the
   queue, and because v1 has no idempotency key, **the queue's `request_id` is the only dedupe that
   exists** — never resend a prompt that was accepted (§5.2, E134).
7. **The old repo's hand-rolled dual-era MCP server should be thrown away.** `rmcp 3.12.0` serves
   `2026-07-28` **and** `2025-11-25`+ from one process: `server/discover`, legacy `initialize`,
   `-32022` with `supported`/`requested`, `resultType: "complete"`, `ttlMs`/`cacheScope` caching,
   `Mcp-Method`/`Mcp-Name`/`Mcp-Param-*` headers, MRTR, the tasks extension, and stateless Streamable
   HTTP — the exact matrix `mcp-server.md` hand-built twice (§6.1, E126).
8. **The Windows sandbox claim has to shrink to be true.** `[workspace.lints.rust] unsafe_code =
   "forbid"` is absolute (`forbid` cannot be overridden by an inner `allow`), and AppContainer/network
   denial is FFI. Step 10 ships staged copy + Job Objects + the `fs/*` gate and says **network is open**;
   AppContainer is a separate helper artifact in step 12 (`codedon-platform`'s documented opt-out)
   (§7.1, E130).
9. **Receipts: the standard-shaped evidence is the *export*, not the format.** `in-toto 0.4.0` is stale
   (2024-12), DSSE's PAE is ~20 lines, and no standard has the four-valued verdict with coverage and
   defeaters. The v1 that ships is receipt/1 JSON + first-party verdict engine + `minisign` signature +
   hand-rolled in-toto/DSSE export; Sigstore is deferred with a named trigger (§8, E135).
10. **The agent UI is unchanged technology and changed information.** Step 6's React Aria + TanStack
    Virtual pins stand; what changes is that the panel now has `subagent_update` capsules, compaction and
    notice rows, config-option selectors, and a queue strip whose rows are **engine rows**, never local
    merges (§9, E137).

**The three decisions a reader may disagree with, stated plainly:**

(a) **No hand-rolled ACP JSON-RPC, and no `unstable_protocol_v2`** — the opposite conclusion from step 8,
where the LSP/DAP framing layer was deliberately first-party. The difference is that ACP's SDK is the
*protocol owner's* own implementation (Apache-2.0, released ~weekly, with a conformance test kit),
whereas `async-lsp` was a third-party wrapper that could not cancel an outbound request. We speak v1 and
take the SDK's types; we do **not** take its optional `process` feature's kill guarantee as sufficient on
Windows (§3.1, E118/E125).

(b) **MCP grows a task surface rather than keeping every refusal.** `rmcp` implements the
`io.modelcontextprotocol/tasks` extension (§6.6); the old server refused `tasks/*` because it had no
long-running tools. Step 10 still **does not advertise** the extension — none of the ~21 tools blocks
past its own timeout — but the refusal flips from "not implemented" to "**not declared**", and the first
tool that needs it (a full `git_commit`/verify pipeline, or `computer_*`) adopts `TaskManager` instead of
a bespoke poll route (§6.6, E127).

(c) **The AppContainer sandbox is deferred, not faked.** The architecture's §6.4 promised "on Windows the
AppContainer helper is the intended backend so network can actually be denied". That cannot be a
workspace crate under `unsafe_code = "forbid"`, and shipping a helper binary in step 10 would put a
signed, FFI-bearing, ACL-writing artifact on the critical path of the *agent* step. Step 10 ships the
honest lower tier (staged + job limits + `fs/*`, network open) with a measured probe, and the tier table
in the contract names what is missing (§7, E130/E132).

---

## 1. Method

1. Read the requirements and boundaries first: §6.1–§6.8 (A1–A8), §2.6 (tenancy), §8.2 (tables), §8.5
   (session logs), §8.6 (receipts), §10 V1–V8, §12/§12.1/§12.3 (licence gate, the `agent-client-protocol
   5.6.1` and `rmcp 3.x` rows already in §12.1), §14 step 10 and Phase 2, §15 risks.
2. Read the repository, not a summary: `Cargo.toml` (workspace pins, `[workspace.lints.rust]
   unsafe_code = "forbid"`, the Tauri-shell exclusion), `deny.toml` (**targets** =
   `x86_64-pc-windows-msvc` + `aarch64-apple-darwin` only; the licence allow-list), `crates/model/src/
   event.rs` (the closed `EventType`, `AgentEventPayload`'s "method is a string" comment, `SessionId`/
   `ReceiptId` prefixes), `crates/README.md` (the DAG rules and the "queue/policy half of `agents` is
   pure" rule), `contract/v1/VERSION` (**schema_revision 5**), `crates/core/src/*` (the fs resolver and
   secret classifier the `fs/*` gate must reuse), `crates/engine/tests/support/mod.rs` (the
   `CARGO_BIN_EXE_codedond` harness pattern the fake adapter must fit).
3. Read the previous implementation's own records, which are the specification of behaviour it took 44
   integration tests to settle: `rust-acp-plan.md` §1 (the wire contract, state machine, pre-cancel race,
   event ring bound, permission matrix, `fs/*` gate, `meta.json`, resume, detection, fake adapter),
   `rust-engine.md` §ACP session engine, `sandbox.md` (staged copies, backends, the measured probe),
   `mcp-server.md` §Protocol: dual-era (the era matrix and every refusal), `agents.md` (the terminal
   layer, detection, queue, MCP wiring matrix, review loop, honest gaps), `receipt-design.md` (receipt/1
   and the nine verdict rules), `opencode-rune-generalization.md` (why the queue generalises), `gpui.md`
   §The Agent panel (the UI behaviours that were actually shipped and tested).
4. Read the **current** protocol sources, not the old repo's summary of them: the official ACP Rust SDK
   `README.md`, `md/protocol-v2.md`, `md/transport-architecture.md`, `examples/yolo_one_shot_client.rs`;
   the ACP spec's `docs/protocol/v1/overview.mdx` and `initialization.mdx`; the `rmcp` `README.md` (the
   `2026-07-28`/`2025-11-25` compatibility matrix, discover lifecycle, caching, headers, tasks, stateless
   HTTP); the DSH installation's own package docs (`@deepseek-ai/dsh-acp/README.md`,
   `dsh-acp-app/README.md`, `@deepseek-ai/dsh/package.json`).
5. Queried live registries on 2026-12-02: crates.io `/api/v1/crates/<name>` (max stable, licence, MSRV,
   edition, publish date, features, recent downloads, repository), npm `registry.npmjs.org` for the
   adapters and the UI pins, and the GitHub API for `anomalyco/opencode-rune` (licence, commit
   `301cf1be94f117ee1aa7b76e487b8196c6085696`, the `features/inbox` tree).
6. **Read the source of every candidate that could be a dependency**, not just its summary:
   `agent-client-protocol 5.6.1` (feature list, published files, `AcpAgent` shutdown semantics from
   `transport-architecture.md`), `rmcp 3.12.0` (feature list and the compatibility/refusals text),
   `opencode-rune` `features/inbox/Cargo.toml` (**depends on `rune`, `opencode-ui`, `opencode-kit`,
   `opencode-kernel`, `opencode-platform`, `opencode-storage`, `opencode-runtime`** — the reason it is
   adapted, not vendored) and `features/inbox/src/queue/machine.rs` (states/operations/effects/timeouts).
7. Every important claim is stated so a later step can fail it. Where this pass could not verify
   something (macOS `sandbox-exec` on macOS 26, the v1 schema's exact capability field names for
   `session/resume`, a real adapter's behaviour on this network), it is `[UNVERIFIED]` and names the step
   that must discharge it (§18).

**What this pass does not do.** It creates no crate, runs no adapter, installs no npm package, runs
nothing on macOS, does not measure a turn latency or a token cost, and does not implement the contract
revision it proposes. The step-9 work is read as a dependency, not reviewed.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

**Rust — every version is the current max stable on crates.io on 2026-12-02 and satisfies the
workspace's declared MSRV 1.98** (`rust-version = "1.98"`; both new crates declare 1.88 or lower).

| crate | pin | licence | MSRV | role / note |
| --- | --- | --- | --- | --- |
| `agent-client-protocol` | `=5.6.1` (2026-11-25) | Apache-2.0 (single) | 1.88.0 | The ACP client. Features: **`process`** (spawns the adapter; brings `async-io`, `async-process`, `shell-words`, `rustix`, `windows-sys`), **`stdio`**, `schemars` off. **Never** `unstable_protocol_v2`, never `unstable_*`. `default = []`, so features are explicit. |
| `agent-client-protocol-schema` | (transitive `=1.22.0`) | Apache-2.0 | 1.88.0 | The v1/v2 types; re-exported as `agent_client_protocol::{schema, v1::schema}`. Pinned through the parent — never added directly. |
| `rmcp` | `=3.12.0` (2026-11-26) | Apache-2.0 | 1.88 | The MCP server. Features: `server`, `transport-io`, `transport-streamable-http-server`, `macros`, `schemars`. **Not** `auth`, `auth-client-credentials-jwt`, `reqwest*`, `client*`, `skills-fs`, `elicitation`, `local`. |
| `win32job` | `=2.1.0` (already pinned, step 8) | MIT OR Apache-2.0 | — | Job Object: kill-on-job-close, `ActiveProcessLimit`, process/job memory, per-process CPU. Safe wrappers — no `unsafe` in our crate. |
| `rustix` | `=1.1.6` (already pinned, step 8) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 1.65 | `process::kill_process_group` on Unix for the supervisor's tree-kill path. MIT arm satisfies `deny.toml`. |
| `minisign` | `=0.10.0` (2026-09-25) | MIT | — | Signing receipts/update manifests (Ed25519, the `minisign` file format, the same key family §9.5 already uses for the updater). |
| `minisign-verify` | `=0.3.0` (2026-09-25) | MIT | — | Offline verification in `codedon-receipt`; 12.6 M recent downloads, the verification half only. |
| `sha2` / `hex` / `atomic-write-file` / `tempfile` / `uuid` / `serde` / `serde_json` / `thiserror` / `tracing` / `tokio` / `tokio-util` / `rusqlite` | already pinned | — | — | reused: receipts digests (`sha2`), atomic event/meta writes (`atomic-write-file`), the queue table (`rusqlite`, step 4), `uuid` v7 for queue ids and `sess-` ids (model already owns the prefix). |
| `schemars` | via `rmcp`'s `schemars` feature (`1.2.3`) | MIT | 1.74 | tool `inputSchema`/`outputSchema` generation — **one** schema dialect (JSON Schema 2020-12, which MCP requires). Never added directly. |
| `playwright`/`vitest`/`react-aria-components =1.22.1`/`@tanstack/react-virtual =3.14.31`/React `=19.3.1` | already pinned at step 6 | — | — | the agent panel reuses the step-6 pins; §9 adds no dependency. |

**Pin policy for this step.** `agent-client-protocol` and `rmcp` are **security-critical protocol
parsers** (they consume bytes from a process the user launched) — exactly the class step 4's `rusqlite`
and step 8's `tree-sitter` pins treat as reviewed upgrades. Rule: an exact pin, a `cargo deny` pass, and
**a protocol-golden diff plus a release-notes read** for every bump; a minor bump is never a routine
`cargo update`. Both crates release weekly, so a bump is expected — the rule is *recorded*, not
*forbidden*.

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version on 2026-12-02 | licence | status | why |
| --- | --- | --- | --- | --- |
| **hand-rolled NDJSON ACP client** (the old engine's shape: reader thread, pending map, write lock) | — | — | **rejected now** | it is ~1.5 kLOC of parser + dispatch that the protocol owner already maintains, and it cannot track v1's optional surface (`session/resume`, `session/list`, `session/close`, `set_config_option`, `auth/*`, plan/subagent/compaction updates) without re-deriving the schema. Kept only as the **`--fake-acp-raw` test peer**, where a deliberately different implementation is the point (E118/E138) |
| **`agent-client-protocol` v2** (`unstable_protocol_v2`) | 5.6.1 + feature | Apache-2.0 | **deferred; named trigger** | v2 is Preview (schema `2.0.0-beta.1`, announced 2026-11-20); the SDK says its v2 API "can still change in a minor release". Take it when an adapter this product wants ships v2 — then `Client.v2()` is a module switch, and the queue's `request_id` can become a real `idempotencyKey` (§5.2, §6.3) |
| **`async-lsp`-style third-party ACP wrappers** | — | — | rejected by construction | the reason step 8 rejected `async-lsp` (cannot cancel an outbound request) is the reason this step accepts ACP's *own* SDK; there is no third-party ACP client worth considering |
| **`@agentclientprotocol/sdk`** (TypeScript) | `2.12.0` | Apache-2.0 | rejected for the engine | the engine is Rust and must own the adapter process; the TS SDK is the reference for DSH's own client (`dsh-subagent-acp` pins `1.4.0`), read as prior art only |
| **`in-toto`** (Rust crate) | `0.4.0` (2024-12-11) | MIT | rejected | stale, and Statement v1 + a DSSE PAE are ~60 lines of first-party code; a dependency here would be an unmaintained parser on the signing path (E135) |
| **`dsse`** (Rust crate) | `0.1.7` (2026-11-19) | Apache-2.0 | deferred | 0.1.x and the envelope we need is the *export* form only; PAE is `"DSSEv1 <len> <type> <len> <payload>"` and must be byte-exact, so first-party + a golden test is safer than trusting a 0.1.x. Revisit if a second consumer appears |
| **`sigstore`** (Rust) | `0.15.1` (2026-11-22) | Apache-2.0 | **deferred; named trigger** | keyless signing needs network, an OIDC identity and TUF root updates; its only added claim over a local Ed25519 signature is *transparency*, which the app cannot verify offline and the product does not promise. Trigger: the first receipt a user must hand to a third party who does not trust their key (§8.5) |
| **`ed25519-dalek`** | `3.0.0` (2026-07-06) | BSD-3-Clause | not needed | `minisign` already wraps the signature format including the key id and trusted-comment block; adding a second Ed25519 stack to sign the same bytes invites a format divergence |
| **`ssh-key`** (SSH signature profile) | `0.6.7` | Apache-2.0 OR MIT | deferred to §8.5 v2 | git/SSH signatures are the second-most-likely key a developer has; `minisign` ships first because it is the key the updater already uses (§9.5) |
| **`landlock`** | `0.4.8` (2026-11-20) | MIT OR Apache-2.0 | **rejected** | `deny.toml`'s `[graph] targets` are `x86_64-pc-windows-msvc` + `aarch64-apple-darwin`; Linux is not a product target, so a Linux LSM dependency would never run in a shipped build (E131) |
| **`birdcage`** (cross-platform sandbox) | `0.8.1` (2024-04-19) | **GPL-3.0-or-later** | **forbidden** | `deny.toml`'s allow-list refuses it; also stale and Linux-first |
| **`rappct`** (AppContainer wrapper) | `0.13.3` (2025-10-23) | MIT | rejected for now | 13 months since release; the old repo's measured note is decisive — its convenience launcher passes a non-null `SECURITY_CAPABILITIES` pointer for an empty capability list, which `CreateProcessW` rejects with `E_INVALIDARG`, so the helper built the attribute list directly anyway. When step 12 builds the helper, use **`windows =0.101.0`** (MIT OR Apache-2.0, 2026-11-30) with exactly `Win32_Security_Isolation`, `Win32_System_JobObjects`, `Win32_System_Threading`, `Win32_Storage_FileSystem`, `Win32_Security_Authorization` (E130) |
| **`windows`** in the main workspace | `0.101.0` | MIT OR Apache-2.0 | **deferred to the helper** | the flag surface is enormous (one feature per namespace) and every call is `unsafe`, which `unsafe_code = "forbid"` refuses in a workspace crate. The helper has its own manifest and its own documented `unsafe` justification (§7.3) |
| **`notify`/`jobserver`-style polling for turn settle** | — | — | rejected | the SDK's `on_receive_notification` + a per-session turn oneshot is the mechanism; polling the queue table would be a second source of truth |
| **`nix`** | `0.32.0` | MIT | not needed | `rustix` (already pinned) covers `kill_process_group`; a second libc wrapper adds nothing |
| **`jsonschema`** | `0.64.1` | MIT | deferred | tool argument validation is `serde` deserialisation into the tool's param struct; a JSON Schema validator would be a second schema authority next to `schemars` |
| **`opencode-rune` `features/inbox` as a dependency** | commit `301cf1b` | MIT | **rejected as a crate; adopted as a machine** | its `Cargo.toml` depends on `rune`, `opencode-ui`, `opencode-kit`, `opencode-kernel`, `opencode-platform`, `opencode-storage`, `opencode-runtime` — it is a Rune-UI feature, not a portable crate. The MIT header + commit are recorded in `THIRD_PARTY.md`; the *states, operations, effects and timeouts* are re-implemented (E133) |
| **a client-side queue** | — | — | rejected | §6.8 A3 already rejected it; the evidence is unchanged: a panel reload would lose delivery state, and two windows would disagree |

### 2.3 What is *not* a version question

- **Whether ACP is the agent surface.** Yes — A1 stands: ACP harness, terminal CLI, DSH harness, and
  nothing else. This step builds the ACP half and the MCP tool surface; the PTY half is step 9.
- **Whether the agent gets a model loop.** No — A2 stands: no first-party model client, no provider SDK.
  §10 restates it with the DSH evidence.
- **Whether receipts are authored by agents.** No — A6 stands: turns produce *evidence drafts*; the
  verdict engine derives states. §8 is the mapping, not a new rule.
- **Whether the queue is engine state.** Yes — A3 stands; §5 is the schema and the state machine.
- **Whether the MCP server is one implementation with two transports.** Yes — §6.7; `rmcp` makes that
  literal.
- **Whether subagents are inferred.** No — A4 stands, and the protocol now reports them (E121): the
  design is "render `subagent_update`", not "guess from tool names".

---
## 3. ACP: what the protocol is on 2026-12-02, and what we take from it

### 3.1 Two protocols, one stable one Preview (E119)

The Agent Client Protocol is versioned by a **single integer that only moves on breaking changes**
[VERIFIED `docs/protocol/v1/initialization.mdx` §Protocol version]. On 2026-12-02 there are two:

| | v1 | v2 |
| --- | --- | --- |
| status | **stable** ("Latest" in the docs nav) | **Preview** since 2026-11-20 (announced) |
| types / schema | `agent-client-protocol-schema =1.22.0` (exports `v1::schema` **and** `v2::schema`) | v2 JSON Schema package `2.0.0-beta.1`; the SDK's "schema 1.20/1.21/1.22" notes are schema-**crate** releases, not protocol versions |
| SDK entry | `Client.v1()` / `Agent.v1()` / `Proxy.v1()` | `Client.v2()` … behind `unstable_protocol_v2` |
| wire | `protocolVersion: 1`; JSON-RPC 2.0; NDJSON over stdio | `protocolVersion: 2`; JSON-RPC **batches removed**; held prompts; typed `state_update`; cursors |
| what changed | — | prompt submission separated from turn completion, `messageId` correlation, `idle`/`background` state, `subagent_update`/`session_message`, `tool_call/cancel`+`terminal/cancel`, config options first-class, resume replay with `replay_complete`, cost/usage per session |

The SDK's own words: "**Protocol v2 has been in Preview since schema 1.20: it is ready to build on, and
it is not frozen. The SDK's v2 API can still change in a minor release.**" `[PAIR md/protocol-v2.md]`

**Decision: speak v1 only.** The reason is not conservatism, it is the peers. The three adapters this
product can actually launch were last published **before v2 existed**: `@zed-industries/claude-code-acp
0.16.2` (2026-02-17), `@zed-industries/codex-acp 0.16.0` (2026-06-08); `opencode-ai 1.19.6`
(2026-11-17) is the only one that could plausibly have v2, and it is a CLI whose `acp` subcommand is
detected by `--help`, not a declared protocol version. DSH's ACP server states it is "**an ACP v1 SDK
client**" surface. So a v2-only client today would talk to nothing, and a dual-version client is a
`feature` that costs the v2 API's instability without a peer. The switch is one module import
(`agent_client_protocol::v2`) when a peer ships it — the finding is *recorded so the step is not
re-litigated*, not a door closed.

Two consequences that matter for the design:

1. **Everything typed lives in `agent_client_protocol::v1::schema`.** The SDK re-exports
   `schema::ProtocolVersion`; a connection built by `Client.v1()` is version-guarded and
   `into_protocol::<V2>()` on it fails with `-32603` — the version is in the type, not a runtime flag
   `[PAIR md/protocol-v2.md §High-level v2 sessions]`.
2. **v1's optional surface is bigger than the docs overview page.** The schema (1.22.0) and DSH's
   contract both name `session/list`, `session/resume`, `session/close`, `session/delete`,
   `session/set_config_option`, `auth/*`, and the plan/subagent/compaction/notice updates;
   the `protocol/v1/overview` page still lists only `session/load`, `logout`, `set_mode` as agent
   options. **Read the schema crate, not the docs page** — the docs lag the schema by weeks
   [VERIFIED by comparing the page with `dsh-acp`'s contract and the SDK's v1 `resume_session*`
   helpers; the exact capability field for resume is §18's open item].

### 3.2 The wire, exactly

Client → agent (v1):

| method | params (the fields this product sends) | when / deadline |
| --- | --- | --- |
| `initialize` | `{protocolVersion: 1, clientCapabilities: {…§3.4}, clientInfo: {name: "codedon", title, version}}` | once per process, **20 s** |
| `session/new` | `{cwd, mcpServers: []}` | after init, **20 s** |
| `session/load` | `{sessionId, cwd, mcpServers: []}` | resume `mode:"load"`, **20 s** |
| `session/resume` | `{sessionId, cwd, mcpServers: [], replayFrom?: cursor}` | resume `mode:"resume"`, **20 s** |
| `session/prompt` | `{sessionId, prompt: [ContentBlock]}` | per turn, **1800 s** |
| `session/cancel` | `{sessionId}` (**notification**, no id) | cancel / turn timeout / policy deny of the whole turn |
| `session/close` | `{sessionId}` | session close (idempotent; `-32002` = success) |
| `session/set_config_option` | `{sessionId, configId, value}` | model / reasoning-effort selectors |
| `session/list` | `{cwd?}` | the history rail, newest first |
| `authenticate` | `{methodId}` | only when `authMethods` non-empty |

Agent → client (the ones this product must answer):

| method / notification | reply |
| --- | --- |
| `session/update` (notification) | none — the transcript; the taxonomy is §3.3 |
| `session/request_permission` | `{outcome:{outcome:"selected", optionId}}` or `{outcome:{outcome:"cancelled"}}` — **the option is chosen by `option.kind`, never by name or position** (§4.6) |
| `fs/read_text_file` | `{content}` or a JSON-RPC error (§4.7) |
| `fs/write_text_file` | `{}` or a JSON-RPC error (§4.7) |
| anything else (incl. `terminal/*`, `elicitation/create`) | `-32601` with a reason sentence — **not advertised means not called**, and a call we did not advertise is a protocol error, not a feature |

Hard gates the old engine got right and this step keeps:
`initialize.result.protocolVersion` **must equal 1** (anything else is `502 agent_protocol_mismatch` with
both versions and the process torn down, not left half-open); `session/new.result.sessionId` must be a
non-empty string; ids are monotonically increasing integers per client; a response with an unknown id is
dropped silently; a notification carries no id `[PAIR rust-acp-plan.md §1.2]`.

### 3.3 The `session/update` taxonomy — what the transcript must handle (E121)

v1's `sessionUpdate` discriminator (schema 1.22) — the engine forwards the payload **verbatim** and
`codedon-model` never learns the vocabulary (its comment already says so):

| variant | what the UI does with it |
| --- | --- |
| `agent_message_chunk`, `agent_thought_chunk`, `user_message_chunk` | merge into message/thought bubbles; adjacent text blocks join with **no separator** `[PAIR protocol-v2.md client rules]` |
| `tool_call`, `tool_call_update` | a card keyed by `toolCallId`; status is the **latest** update; `pending` is never restored once final |
| `plan` / `plan_update` / `plan_removed` | one checklist that replaces in place (never a growing log) |
| `available_commands_update` | the slash-command list (adapter's own commands) |
| `current_mode_update` / `session/set_mode` results | mode chip where the adapter has modes |
| `config_option_update` | the model / reasoning-effort selectors (whole list replaced, in order) |
| `subagent_update`, `session_message`, `session_message_chunk` | **child-session capsules** — only because the client advertised `subagents` (E121) |
| `compaction_update`, `compaction_summary_chunk` | a "context compacted" row; gated by `session.compaction` |
| `notice` | a notice row (gated by `session.notices`); never a fake assistant message |
| `usage_update`, `session_info_update` | status line facts (tokens/cost, title); not replayed |
| `unknown`/`Other*` | counted as ignored; **never** given a fabricated bubble (the old panel's rule, kept) |

This is the one place where "the adapter's vocabulary is a string" earns its keep: the UI's row model is
a **closed** set of row kinds (`message`, `thought`, `tool`, `plan`, `child`, `notice`, `compact`,
`status`, `error`, `unknown-count`) and the mapping from `sessionUpdate` to row kind is a tested function
in the shell's view-model, not in the engine.

### 3.4 The capability set we advertise — small, deliberate, and tested (E120)

All client capabilities are optional, and **omitted means unsupported** — so the advertise list is a
contract with every adapter `[VERIFIED initialization.mdx]`.

| capability | advertised? | why |
| --- | --- | --- |
| `fs.readTextFile`, `fs.writeTextFile` | **yes** | the `fs/*` gate is the only actually-enforced write boundary for adapters that delegate file IO; it is what makes a staged session's containment real (§4.7) |
| `terminal` (all five `terminal/*`) | **no** | the product already owns PTYs (`codedon-terminald`, step 9), and an adapter's `terminal/create` would create a *second*, differently-limited process tree outside the staged copy. Adapters that need shell access run their own (`execute` tool calls need a permission, §4.6) |
| `elicitation` (form/url) | **no** | ACP elicitation is a structured form mid-turn; the panel's one interaction surface is the permission card, and a second modal protocol would need its own accessibility, cancellation and persistence story for v1. Adapters fall back to permission/`session/update` |
| `auth.terminal` | **no** | no terminal-auth flow is implemented, so advertising it would invite `type:"terminal"` auth methods we cannot run |
| `plan` (`{}`) | **yes** | `plan_update`/`plan_removed` replace the old unstructured plan rows; the panel already renders a checklist |
| `subagents` (`{}`) | **yes** | child sessions are rendered only when announced (A4); advertising is what makes announcements legal |
| `session.compaction` | **yes** | the row is cheap and a compacted context is a fact the user should see |
| `session.notices` | **yes** | a notice row is the honest way an adapter says "I had to truncate" |
| `session.configOptions.boolean` | **yes** | boolean config options are simpler than select-only and some adapters use them |
| `_meta` custom capabilities | **no** | no extension this product needs; a private capability would be a private protocol |

The set is asserted twice: a **golden of the `initialize` params** the fake adapter receives (so a
capability change is a reviewed diff), and a **negative test** that a fake which *does* call
`terminal/create` or `elicitation/create` gets `-32601` and the session survives.

### 3.5 Typed SDK vs hand-rolled: what we take, and what we still own (E118/E125)

`agent-client-protocol 5.6.1` gives us, verified against its source and docs:

- **Roles and builders**: `Client.v1().on_receive_notification(...).on_receive_request(...)
  .connect_with(transport, |cx| async { … })`, plus `Agent`/`Proxy`/`Conductor` roles (the last two are
  not used here) `[PAIR examples/yolo_one_shot_client.rs]`.
- **A stdio child transport with a real shutdown story** (`AcpAgent`): NDJSON framing, malformed lines
  preserved as frames (a JSON array becomes one `-32600` reply with `id:null`, and the connection stays
  usable), invalid UTF-8 replaced with U+FFFD rather than killing the connection, stdin closed on
  finish, **1 s grace**, then `SIGTERM` to the **process group** and `SIGKILL` after 2 s on Unix, and a
  bounded stderr tail attached to the error `[PAIR md/transport-architecture.md §Use Cases]`.
- **High-level session helpers** in v1: `build_session*`, `load_session*`, `resume_session*`,
  `SessionBuilder`, `ActiveSession`, `SessionMessage`.
- **Cancellation plumbing**: a responder's `cancellation` future lets a permission card be answered
  `cancelled` when `$/cancel_request` arrives, instead of holding a dispatch loop
  `[PAIR protocol-v2.md client rules]`.
- **`Channel::duplex()`**: an in-process transport for unit tests (used only for the crate's own tests,
  never for the gate — §11).

What we still own, because the SDK deliberately does not:

| the SDK leaves it to the client | our implementation |
| --- | --- |
| **the process tree** (Windows kills only the process; npm `.cmd` shims spawn grandchildren) | `win32job` Job Object with kill-on-close, `ActiveProcessLimit`, memory and CPU (§4.4) |
| **the event ring, its truncation and the JSONL mirror** | §4.5 |
| **the prompt queue** (v1 has none) | §5 |
| **the permission policy** | §4.6 |
| **the `fs/*` gate** | §4.7 |
| **the session registry, supervisor, persistence** | §4.3 |
| **resume semantics across a dead process** (`session/load` vs `session/resume` vs replay) | §4.9 |
| **the transcript projection** (row kinds, dedupe by seq, caps) | §9 |

**The Windows tree-kill finding (E125).** The SDK's SDK-side kill on Windows is documented as "the
process is killed" — one process. The old engine's measured behaviour is why that is not enough: npm
installs adapter shims as `.cmd`, and `CreateProcess` on a `.cmd` runs `cmd.exe /c node …`, so the node
child is a grandchild. Step 8 already chose the remedy for language servers (`win32job 2.1.0` +
`Command::creation_flags`), and step 10 reuses it: **every adapter process is created inside a Job Object
before it can spawn**, and the session owns the job handle. This is the same mechanism that gives the
process-count/memory/CPU limits in §7 — one object, two jobs (tree-kill and limits).

### 3.6 Cancellation, turn settle, and the pre-cancel guard (E122)

Four separate mechanisms, and conflating them is the classic bug:

1. **`session/cancel`** (notification) — asks the agent to stop foreground work. v2 requires the agent to
   emit `idle` with `stopReason:"cancelled"` **before** starting new foreground work, and reserves
   `cancelled` for client-initiated stops; work the agent stops itself uses another reason
   `[PAIR protocol-v2.md]`. v1 is looser, but the client must still not *assume* a reason.
2. **`$/cancel_request`** — cancels one pending JSON-RPC request (a held prompt in v2; a permission or
   elicitation request that the agent stopped waiting for). The agent **must** send it for each
   permission/elicitation it abandons after a `session/cancel`; the client answers such a permission with
   the `cancelled` outcome.
3. **`-32800` (`Request cancelled`)** — the answer a prompt gets when the agent dropped it before
   insertion. It is *not* an error to surface as a failure; it is a normal "never ran".
4. **The client's own pre-cancel guard** — a cancel can arrive between "turn accepted" and "prompt
   written"; forwarding `session/cancel` for a prompt the agent never saw makes some agents clear their
   cancel state and wait forever. The old engine checks `turn.cancel_requested` **before** writing the
   prompt and settles the turn as `cancelled` without contacting the agent; that flag stays, and the
   SDK does not provide it because it is a policy, not a protocol rule `[PAIR rust-acp-plan.md §1.6]`.

**Turn settle** (one place, one function): `stop_reason` from the agent's `PromptResponse` wins; else
`cancelled` if a cancel was requested; else `error` when an RPC/protocol error ended the turn — a polling
client needs a terminal marker either way, and `stop_reason` is **normalised from the adapter's
vocabulary, never invented** (§6.2). The turn clock is 30 minutes; on timeout the engine sends
`session/cancel` and settles through the cancel path plus an error row.

### 3.7 What ACP does not give us (so nobody re-litigates it)

- **No queue.** A second prompt while a turn runs is the agent's decision (§5).
- **No enforcement.** `fs/*` is *performed by the client*, so the client enforces it; an adapter that
  writes files itself bypasses the gate entirely. That is why the sandbox is a **staged copy + OS limits**
  (§7), and why the docs say which tier is active per session.
- **No identity.** The agent is a local process running as the user; `agentInfo` is a self-declaration.
  Attribution in receipts is therefore `producer: agent` with the *adapter identity*, never a claim about
  which model ran (§8.3).
- **No trust.** The adapter's tool calls and its own permission prompts are the adapter's business; the
  engine's policy is a consent gate in front of it. The honest sentence the old docs used stays:
  "consent plus the measured boundary — not a kernel sandbox around the agent".

---

## 4. `codedon-agents` — crate shape and machines

### 4.1 Two halves, one crate, and the DAG rules that shape them

`crates/agents/` (package `codedon-agents`) depends on `codedon-model` and `codedon-core`
(the graph in §3.2: `agents → core → model`), and on nothing else in-workspace. It follows the crate
rules that already exist:

- **The queue/policy half is pure** (§3.2 rule 5): `policy.rs`, `queue/machine.rs`,
  `queue/plan.rs` (the drain decision), `capabilities.rs`, `bundles.rs` — no filesystem, no clock, no
  network; IO arrives through traits (`Clock`, `QueueStore`, `Spawner`) that the engine supplies. This is
  what makes the 19-case matrix and the queue suite table-driven unit tests, not integration tests.
- **The IO half is the engine's**: `SessionRegistry` (map + supervisor), `Spawner` (SDK transport +
  Job Object), `Store` (SQLite), `Transcript` (ring + JSONL), `Adapters` (detection/install). The engine
  crate mounts the `/v1/agents/*` routes and owns the tokio runtime (§3.2 rule 2: feature crates never
  depend on the engine).
- **No `terminald` dependency** (§3.2 rule 4): `codedon-agents` never links the terminal daemon. The
  `terminal_*` MCP tools read sessions through the engine's own `codedon-terminal` facade — the MCP crate
  is a client of `/v1`, not of `codedon-agents` (that is what keeps the DAG acyclic and lets the stdio
  server be a thin binary).

```
crates/agents/src/
  lib.rs            // public: AgentService, HarnessId, Policy, AgentError, DTOs re-exported from model
  policy.rs         // ToolCategory, PermissionRoute, select_option  (pure, 19-case table)
  session.rs        // the state machine type, turn, pending permissions, remembered kinds (pure state)
  queue/machine.rs  // delivery machine (pure)                 §5.2
  queue/store.rs    // QueueStore trait + SQLite impl (engine side)
  rpc.rs            // thin wrapper over agent_client_protocol: connection, handlers, deadlines
  spawn.rs          // AcpAgent + Job Object + env scrubbing + stderr tail  (cfg(windows)/cfg(unix))
  fs_gate.rs        // resolve_fs_path, read/write handlers, refusal codes, audit
  ring.rs           // EventRing (2 000 / 64 KiB, two-stage bound), since(), meta
  jsonl.rs          // append + flush, never trimmed, per-session file
  registry.rs       // sessions map, supervisor tick, idle reap, crash reap
  adapters.rs       // harnesses.json parse/merge, detection cache, probes
  install.rs        // the npm install job (kind-dispatched job, argv only)
  annotations.rs    // anchors, re-resolution, the batch-to-prompt builder
  attribution.rs    // per-turn git snapshot + changed-path hint (LRU 4 096)
  transcript.rs     // projection: ring events -> row kinds (used by the engine's route and tests)
```

### 4.2 The session machine

```
AgentSession {
  id: sess-<ulid>, workspace: ws-…, backend: Acp{harness, adapter_version}|Terminal{session_id},
  harness: "claude-code"|"codex"|"opencode"|"dsh"|"custom", cwd, policy: ReadOnly|WorkspaceWrite|Full,
  sandbox: Staged{stage_id}|None, state: Starting|Idle|Prompting|Halted|Exited|Closed,
  created_at, last_activity_at, turn: Option<{id, started_at, stop_reason}>,
  queue: QueueRef, meta: SessionMeta
}
```

Transitions (the old machine, which passed 44 integration tests, plus the two step-10 additions):

| from | event | to | notes |
| --- | --- | --- | --- |
| — | create | `Starting` | spawn, `initialize`, `session/new`, then `Idle`; any failure → `Exited` with `exit_reason:"start_failed"` and a 502 family code |
| `Starting` | init ok | `Idle` | `protocolVersion` mismatch tears down (§3.2) |
| `Idle` | prompt accepted | `Prompting` | one turn at a time; the turn id is `turn-<n>` |
| `Prompting` | prompt response / error / cancel | `Idle` or `Halted` | settle writes `agent.turn` + drains the queue (§5.4) |
| `Idle`/`Prompting` | policy deny of the whole turn, restart, or a fatal transport error | `Halted` | a halt is a *user-visible* stop; nothing auto-restarts |
| any | process exit (latched by the reader) | `Exited` | stays **listed** and keeps its slot until closed (§6.2) |
| `Exited` | close | `Closed` | answers pending permissions `cancelled`, writes meta, closes the ring |
| `Halted` | resume/restart (a user action) | `Starting` | restart refuses while `turn.active` |

Rules kept from the old engine, each with its reason: **`Exited` sessions stay listed** (the user sees
what died); **restart refuses during a turn** (`agent_turn_active`); **close answers every pending
permission with the ACP `cancelled` outcome before killing** (otherwise an adapter blocks on a dead
card); **a 1 s supervisor tick** reaps idle sessions (default 900 s, configurable), reaps dead adapters
(marks `Exited` with the process exit and the stderr tail) and **never restarts an adapter silently** —
a restart is a user action or the explicit `restart on crash, once, then halt` policy.

### 4.3 Persistence: rows are the index, the transcript is the file

Two stores, one source of truth each (this is §6.2's decision and §8.5's "session logs"):

- **SQLite** (step 4's database, migration + `user_version` bump): the *index* — sessions, turns, the
  queue, permission decisions, annotations, and the adapter install ledger. A reader can query "which
  sessions are halted" or "how many prompts are queued" without parsing a session blob
  (this is the §6.3 improvement over the old `meta.json`, and the reason the queue is **its own table**).
- **`<workspace>/agent-sessions/<sess-id>/events.jsonl`**: the transcript — append-only, one JSON object
  per line, `flush` on every append, **never trimmed**. `<meta.json>` is not a second store: the row is
  authoritative, and a `session.json` written beside the JSONL is a *portable export* (for moving a
  session between machines) that is regenerated, never read as truth.

Proposed schema additions (names deliberately `agent_*` so they cannot collide with the step-4 tables;
the migration is step 10's, and the step-4 gate's "15 tables" becomes 15 + N):

```sql
CREATE TABLE agent_sessions (
  id            TEXT PRIMARY KEY,             -- sess-<ulid>
  workspace     TEXT REFERENCES workspaces(id),
  harness       TEXT NOT NULL,                -- claude-code | codex | opencode | dsh | custom
  adapter       TEXT,                         -- resolved argv[0] basename + version, if probed
  cwd           TEXT NOT NULL,
  policy        TEXT NOT NULL,                -- read-only | workspace-write | full
  sandbox       TEXT NOT NULL,                -- none | staged:<stage_id>
  tier          TEXT NOT NULL,                -- t0..t3 (§7.2) - what was measured, not claimed
  state         TEXT NOT NULL,
  exit_code     INTEGER,
  exit_reason   TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  last_activity TEXT NOT NULL,
  acp_session   TEXT                          -- the adapter's session id
);
CREATE TABLE agent_turns (
  id           TEXT PRIMARY KEY,              -- turn-<n> (per session)
  session      TEXT NOT NULL REFERENCES agent_sessions(id),
  seq          INTEGER NOT NULL,
  prompt_sha256 TEXT NOT NULL,                -- never the prompt text in SQLite
  started_at   TEXT NOT NULL,
  ended_at     TEXT,
  stop_reason  TEXT,
  error        TEXT,
  UNIQUE(session, seq)
);
CREATE TABLE agent_queue (
  id           TEXT PRIMARY KEY,              -- qt-<ulid>
  session      TEXT NOT NULL REFERENCES agent_sessions(id),
  position     INTEGER NOT NULL,              -- FIFO slot; reorder rewrites positions in a transaction
  text         TEXT NOT NULL,                 -- ≤32 000 chars (queued); direct prompts are not stored
  request_id   TEXT,                          -- idempotency key; UNIQUE per session when present
  state        TEXT NOT NULL,                 -- queued | sending | sent | failed
  attempts     INTEGER NOT NULL DEFAULT 0,
  next_attempt TEXT,                          -- backoff deadline (RFC3339), null when not failed
  error        TEXT,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL,
  UNIQUE(session, request_id)
);
CREATE INDEX agent_queue_drain ON agent_queue(session, state, position);
CREATE TABLE agent_permissions (
  id           TEXT PRIMARY KEY,              -- pm-<n> (per session)
  session      TEXT NOT NULL REFERENCES agent_sessions(id),
  turn         TEXT REFERENCES agent_turns(id),
  category     TEXT NOT NULL,                 -- read | write | exec | network | other
  inside_cwd   INTEGER NOT NULL,
  decision     TEXT NOT NULL,                 -- allow_once | allow_always | deny | cancelled | unavailable
  policy_sha256 TEXT NOT NULL,                -- the approval is bound to the policy, not to prose
  nonce        TEXT NOT NULL,
  tool_kind    TEXT,
  tool_title   TEXT,
  at           TEXT NOT NULL
);
CREATE TABLE agent_annotations (
  id           TEXT PRIMARY KEY,              -- ann-<ulid>
  workspace    TEXT NOT NULL,
  target_kind  TEXT NOT NULL,                 -- diff_hunk | file_range | terminal_range
  target_path  TEXT,
  content_hash TEXT NOT NULL,
  context_before TEXT, context_after TEXT,
  body         TEXT NOT NULL,
  resolved     INTEGER NOT NULL DEFAULT 0,
  created_at   TEXT NOT NULL
);
CREATE TABLE agent_adapters (
  id           TEXT PRIMARY KEY,              -- claude-code | codex | opencode | dsh | custom:<name>
  source       TEXT NOT NULL,                 -- env | config | detected | installed
  command      TEXT NOT NULL,                 -- JSON array, argv only, never a shell string
  version      TEXT,                          -- probed; NULL means "not probed" (never a guess)
  package      TEXT, pinned_version TEXT, install_dir TEXT,
  installed_at TEXT
);
```

### 4.4 Spawning, supervision and the Job Object

Order matters, and it is the same order step 8's LSP supervisor uses:

1. **Resolve argv** from the registry (`harnesses.json` + `CODEDON_AGENT_<ID>` env + detected adapter),
   never a shell string; on Windows a `.cmd`/`.bat` program is run as `COMSPEC /c <argv…>` with the argv
   still a list (`acp_spawn_argv`'s rule, kept — npm's `.bin` shims are why).
2. **Create the Job Object** (`win32job`): `limit_kill_on_job_close(true)`, `ActiveProcessLimit`,
   `JobMemoryLimit`, `PerProcessUserTimeLimit` from the policy's limits (§7.4). The job is created
   *before* spawn and the child is assigned immediately; the documented race (a very fast child could
   touch something before assignment) is **recorded on the session**, not hidden.
3. **Spawn** with `tokio::process::Command` (`stdin/stdout/stderr = piped`, `kill_on_drop(false)`) and
   hand the pipes to `AcpAgent`. The session owns the child; a drop-guard kills the job.
4. **Scrub the environment**: only `PATH`, the platform essentials, and the harness's own variables;
   no engine token, no `CODEDON_*` secrets, no proxy unless the user set one. A staged session also gets
   the redirected home (`HOME`/`USERPROFILE`/`APPDATA`/`TEMP`) when a sandbox backend applies one.
5. **Bound the reader**: the SDK's transport caps a line at its own limit; our *stderr* tail is bounded
   (16 KiB, last 20 lines, 200 chars/line) and is attached to the exit event, never parsed as protocol.
6. **Supervise** at 1 s: exit latch, idle reap, deadline enforcement for pending permissions (a pending
   card older than the turn is answered `cancelled` and audited), and process-alive poll on the view.

### 4.5 The event ring, its bound, and the JSONL mirror

The old contract is kept because it is the one that makes "the transcript is incomplete" **honest**:

- Ring of **2 000** events, each `{seq, ts, type, payload}` with `type ∈ {status, update, permission,
  error, tool}`; `update` carries the ACP `session/update` payload verbatim so `sessionUpdate` keeps its
  protocol kind.
- Per-event cap **64 KiB**, three stages (exactly the old shape, because the parity tests compare bytes):
  (1) fits → as-is; (2) recursively truncate strings to 4 096 chars + `…` and set `_truncated:true`;
  (3) still too big → `{_truncated:true, _original_bytes:N, sessionUpdate:<discriminator>}`, where the
  discriminator comes from `sessionUpdate`/`kind`/`type` in that order.
- `since(since) → (events, next_seq, meta)` with
  `meta = {dropped, emitted, first_seq, last_seq, count, gap, persist_error}` and
  `gap = since > 0 && first_seq > 0 && since < first_seq - 1`. A client that falls behind is told.
- JSONL append + flush per event; a write failure sets `persist_error` and **never fails the session**
  (the ring keeps working, the view says the transcript is not durable).
- **Dedupe is the client's job and the contract helps it**: every event carries `seq`, `?since=` is the
  cursor, and a page is sorted before it is applied (§9.3).

Why this is not a database: a transcript is an append-only *file* whose only consumer is a cursor reader;
putting per-token rows in SQLite would put the write-behind path (step 4) on the hottest path in the
product. The SQLite rows index *turns*, not events.

### 4.6 The permission policy: the 19-case matrix, and approvals bound to actions

Category mapping from the ACP `toolCall.kind` (lowercased): `read|search|think → read`,
`edit|delete|move → write`, `execute → exec`, `fetch → network`, anything else → `other`; missing kind →
`other`.

| category | `read-only` | `workspace-write` | `full` |
| --- | --- | --- | --- |
| `read` | allow | allow | allow |
| `write` inside `cwd` | deny | allow | allow |
| `write` outside `cwd` | deny | prompt | allow |
| `exec` | deny | prompt | allow |
| `network` | deny | prompt | allow |
| `other` | deny | prompt | allow |

…which is **18 cells**; the **19th case** is the *remembered kind*: an `allow_always` answer on a kind
allows that exact kind without a prompt until the session ends (and is cleared by `restart`), audited
`agent.permission` with the decision. The architecture's "19-case permission matrix" is exactly this
count — the record states it so the gate number is not ambiguous.

Rules layered on top, in the old engine's order (which is the order that passed the tests):

1. `read` always allows, even under `read-only` (denying reads makes every harness useless and pushes it
   to its own file APIs, where the gate cannot see it).
2. A remembered kind allows.
3. Then the matrix.
4. `inside_cwd` is computed from `toolCall.locations`: **every** entry must be an absolute path whose
   realpath is inside the session `cwd`; an absent or empty list means **outside** (fail-closed).

Answering (the rule that stops the client inventing a grant): the engine **never invents an
`optionId`**. It picks by `option.kind`, first occurrence wins:
`allow* → (allow_once, allow_always)`; `deny* → (reject_once, reject_always)`; for a deny decision it
falls back to *any* kind starting with `reject`; otherwise it answers
`{outcome:{outcome:"cancelled"}}`. ACP itself now says a `selected` outcome "is not approval by itself"
and must be matched against the offered options `[PAIR protocol-v2.md agent rules]` — the engine's rule
is the client-side mirror of that.

**Approvals are records, not prose** (§6.4): each answered prompt writes `{action, approver, decision,
policy_sha256, nonce, at, tool_kind, category, inside_cwd}`. A **missing answerer is `unavailable`,
never a grant** (the fail-closed rule adopted from DSH's approval model): if the UI is gone, the turn
blocks until the turn clock or cancel, and the receipt records `unavailable`.

`full` deserves its own sentence: it does not remove the matrix, it resolves every cell to allow. The UI
must not offer "always allow" there (nothing is being remembered) and keeps the local-process warning —
the old panel's rule, kept verbatim in §9.5.

### 4.7 The `fs/*` gate

`fs/read_text_file` / `fs/write_text_file` are performed by the engine, so confinement is real *here* —
which is also why the docs must say it is not a sandbox around the process. Checklist (each line is a
test in G10-5):

**Resolve (both calls)**: `path` must be a non-empty absolute string → lexical normalise → `realpath`;
the realpath must be inside `session.cwd` (or, for a staged session, the stage tree); no component may be
`.git`, `.hg`, `.svn`. Failure → `-31001 outside_root`.

**Read**: credential-shaped basename → `-31002`; missing → `-32002`; binary prefix → `-31003`;
> 1 MiB → `-31004`; non-UTF-8 → `-31003`. Optional `line`/`limit` window — with the old precedence quirk
kept (`(line is int and line > 1) or (limit is int)`), because a "cleaner" version changes behaviour for
`{"line": 1}` and the tests were written against the quirk.

**Write**: `content` must be a string (`-32602`); credential-shaped filename → `-31002`; payload > 1 MiB
→ `-31004`; secret-looking content → `-31002`; symlink → `-31001`; directory → `-32602`; an existing
binary file → `-31003`; the nearest existing ancestor whose realpath escapes the root → `-31001`; then
create parents and write **atomically** (same-directory temp + fsync + rename, preserving mode where the
file exists), record attribution `confirmed`/`fs_write`, audit `agent.fs_write` with
`created|overwritten`, reply `{}`.

Every handled call appends a `tool` event `{kind:"fs_read"|"fs_write", session, path, allowed, bytes,
created?, reason?}` and touches `last_activity`. All path/secret logic is **reused from `codedon-core`**
(`canonical_within`, `secret_filename_kind`, `secret_content_findings`, `binary_prefix`,
`mutation_target`), not re-implemented — the step-5 security suite is the test of those functions, and
this step must not fork them.

### 4.8 Adapter registry, detection and install

A first-class `harnesses.json` (user + defaults), not a hard-coded preset table (§6.6):

```
{ id: "claude-code", kind: "acp",
  command: [<resolved absolute path>],          // argv, never a shell string
  acp: { adapter: "claude-code-acp", npm_pin: "0.16.2" },
  detect: ["claude", "--version"],
  capabilities: { loadSession: true, resume: true, mcpConfig: ".mcp.json", mcpFlag: "--mcp-config" },
  install: { hint: "npm i -D @zed-industries/claude-code-acp@0.16.2", npx: false },
  docs: "https://…" }
```

Detection (the old contract, which is unusually honest and worth keeping): probe `argv[0]` then
`<cli> --version` with a **3 s cap** and a **60 s cache**; report `detected:false` rows so the UI can show
what is missing; a probe that times out reports `version_timeout:true` **with no guessed version**; the
cache is keyed by the config/installed file mtimes so editing `harnesses.json` invalidates it
immediately. Precedence: `CODEDON_AGENT_<ID>` env > `harnesses.json` > detected adapter.

Windows resolution order matters and is copied: `.cmd`, `.exe`, `.bat`, `.ps1`, extensionless —
`CreateProcess` cannot run the extensionless npm shim. Install is an ordinary argv job
(`npm install --prefix <data>/tools/agents --no-audit --no-fund --save-exact <pkg>@<pin>`, 900 s cap),
then probe, then write the `agent_adapters` row and invalidate detection. Refusals:
`agent_unknown_adapter`, `agent_adapter_ready`, `agent_npm_missing`, `agent_install_failed` (with exit
code + stderr tail).

Capability flags drive the UI rather than being decoration (this is the whole point of the registry): a
backend without `loadSession`/`resume` offers **Replay**; one without MCP config support offers the
snippet; a terminal-only CLI offers **Relaunch** and never an invented resume flag. §10.3 turns this into
a per-adapter table using DSH's own declared limits.

### 4.9 Resume: three modes, each named honestly

ACP v1 now has **two** resumption mechanisms, and the old engine had one, so the contract has three
modes:

| mode | what happens | when it is offered | what the UI must say |
| --- | --- | --- | --- |
| `load` | the adapter rehydrates the conversation (`session/load`); the engine replays nothing | the adapter advertises `loadSession` | "reopened by the adapter" |
| `resume` | `session/resume` reconnects to a session the adapter persisted; optional `replayFrom` replays history | the adapter advertises it (DSH: yes; claude-code-acp: load only) | "reconnected; history replayed by the adapter" |
| `replay` | a **fresh** adapter process with the recorded prompts re-sent as a context preamble | always available; the only fallback | "a new session re-sent the last N messages; tool calls re-run and approvals still apply" |

`409 agent_load_unsupported` with `modes:["replay"]` remains the correct answer when neither is
available (the old behaviour). The replay preamble is fixed and clamped: "Context from a previous
codedon session with <agent>…" + the last 12 messages (`[user] …`/`[assistant] …`, 1 200 chars each,
6 000 total, `… [context truncated]`), audited `agent.session.replay`. **A failed load must not clobber
the transcript**: hydrate turns from the index *before* starting, and on failure restore the previous
session row and delete a re-created stage (the old engine's rollback, kept).

### 4.10 Attribution, annotations, child activity

- **Per-turn git snapshot** at turn start and end (commit/tree + dirty-set digest) recorded on
  `agent_turns`; paths that appear during a turn are *linked* to the session as a **heuristic**
  (`agent_session` on review rows) and labelled as a hint, never as proof — the agent runs as the user
  (§6.2, `agents.md`'s honest gap). A hunk with no link says `manual edit`.
- **Annotations** (§6.5) are comments pinned to `(workspace, target: diff-hunk | file-range |
  terminal-range, anchor)` with `anchor = {path, content_hash, context_before/after}` so they survive
  line shifts and are re-resolved on open. **One** "send notes to agent" action batches all unresolved
  annotations into a single prompt — which is then a queue item, so it inherits delivery states and a
  receipt. The model is adapted from opencode-rune `features/annotations` and Orca's review flow; the
  step-10 implementation is the *anchor + batch* part, and the per-hunk review surface is the existing Git
  diff (no new merge UI).
- **Child activity** (§6.8 A4, now implementable — E121): a `ChildActivity` enum in `codedon-model` fed
  only by `subagent_update`/`session_message`; when a harness reports nothing, the UI shows nothing.
  **No inference from tool names, ever** — the old panel's rule and the ADR's falsifier agree.

---

## 5. The prompt queue and outbox

### 5.1 What opencode-rune actually contains (E133)

The upstream is **two machines**, not one, and both are Rust but Rune-UI-bound:

| upstream | what it is | reusable? |
| --- | --- | --- |
| `features/inbox/src/queue/{machine,mod,edit,restore,run,view,drag}.rs` | the **UI queue machine**: `State::{Idle, Editing, Mutating, EditingWhileMutating}`, `Operation::{Steer, Remove, Undo, Requeue, Delete, Edit, Reorder, First}`, `Effect::{Load, Restore, Merge, Run, Abort, Failed, Reverted, UndoShell}`, timeouts (`MUTATION_TIMEOUT_SECS = 60`, `GONE_SECS = 30`, `UNDO_DOUBT_SECS = 60`) | **the model, not the code** — it imports `opencode_kit::model::{Delivery, InboxItem}`, `rune::machine::{Attempt, Effects, Seq}` and `opencode_ui::prompt_history::Entry`; `Cargo.toml` depends on `rune`, `opencode-ui`, `opencode-kit`, `opencode-kernel`, `opencode-platform`, `opencode-storage`, `opencode-runtime` |
| `features/inbox/src/send_failed/{machine,outbox,reason,receipt,row,store,view}.rs` | the **durable outbox**: a failed delivery is a first-class row with a reason, a receipt, a store and a view | the *idea* (failure is visible, retry is explicit) — which the old codedon engine already adopted into `engine/src/acp/queue.rs` |
| `crates/opencode-kit/src/model/inbox.rs` | the neutral row model (`InboxItem`, `Delivery`) | the shape `{id, text, state, attempts, error}` is the one §6.3 already specifies |

So "port opencode-rune's MIT queue state machine" (the architecture's words) means: **read the machine,
re-derive it in our types, keep the attribution header and the commit** — `// Adapted from opencode-rune
(MIT), features/inbox/src/queue/…, commit 301cf1b` plus a `THIRD_PARTY.md` row. It does **not** mean a
path dependency (which would drag a UI framework into the engine) and it does not mean vendoring (the
crate does not compile without the whole desktop).

The decisive difference from the upstream context: OpenCode has a **server-side inbox** — the queue lives
on the server, and the UI machine is a *projection* with admissions, cancellations, `queue.synced` and
`queue.updated` events. ACP v1 has **no inbox at all** (E134), so codedon's engine must *be* that server:
the delivery machine moves into the engine, and only the interaction machine (edit/undo ordering) stays in
the shell. §5.2–§5.5 is the engine half; §5.6 is the shell half.

### 5.2 The engine's delivery machine (the state machine that is a gate)

Per session, one queue. Items:
`{id: qt-<ulid>, text, request_id?, state: queued|sending|sent|failed, attempts, next_attempt?, error?,
position, created_at, updated_at}` plus read-side `chars` and `retry_after_ms`.

```
            enqueue (turn running)                  begin_next (turn settled)
   Idle ─────────────────────────► Idle ──────────────────────────────────► Sending
     ▲                                                                        │
     │   retry (explicit, from the user)      delivered (prompt accepted)    │
     └────────────────────────────────────────────────────────────────────────┤
                                                                              │ failed
                        cancel (drain stops, items stay)                      ▼
   Idle / Sending ────────────────────────────────────────────────────►  Halted
                        retry resumes the drain; a later prompt does not
```

Numbered rules (each is a test in G10-6):

1. **FIFO over `position`**; `sent` receipts keep their row but are skipped (the cap counts *unsent*).
2. **Cap 50 unsent** per session (`agent_queue_full`); settled `sent` rows are pruned first so the cap
   bounds pending work, not history. A queued prompt is bounded at **32 000 chars**; a **direct** prompt
   (no queue, engine idle) keeps the 100 000 cap.
3. **`sending` is one attempt.** A `session/prompt` that the adapter accepts settles `sent` and starts a
   turn; a refusal settles `failed` with the adapter's own error **and the drain halts** — there is no
   invisible retry loop, only the explicit retry route.
4. **Retry backoff**: the first retry is immediate; repeated failures back off 1, 2, 4 … capped at 30 s,
   expressed as `next_attempt` and enforced by the retry route (`agent_retry_backoff` with
   `retry_after_ms`), never by a background loop that could hammer a broken adapter.
5. **Cancel stops the drain, it does not clear the queue.** `agent.session.cancel` marks the queue
   `halted`; queued prompts stay queued and are **not** sent by the turn the cancel ends; a retry (or
   "send now" once idle) resumes. A later normal prompt does **not** silently resurrect the drain.
6. **Edit** rewrites a `queued` prompt in place (same id and position); a `sending`/`sent` row cannot
   change (`agent_queue_item_in_flight` / `agent_queue_item_sent`); editing a `failed` row clears the
   error and puts it back in line, and the drain stays halted until a retry.
7. **Remove/Restore**: removal is immediate; the removed row's snapshot and position are kept so the UI
   can offer "undo" (the upstream restore path). Persisted, so a panel reload keeps the undo.
8. **Reorder** takes exactly the set of queued ids (a permutation) — otherwise `agent_invalid_reorder`.
9. **Idempotency by `request_id`**: a repeated `request_id` returns the existing row with
   `deduplicated:true`; the `UNIQUE(session, request_id)` index is the enforcement. This is the *only*
   dedupe in v1 (no protocol idempotency key — E134), so **a prompt that was accepted is never
   resent**: `sending` on restart settles `failed` with "the session stopped while this prompt was being
   delivered; retry it" (a restart never claims delivery).
10. **The queue is per session, not per turn**; a turn ends → drain; a turn starts → the queue's
    `sending` item *is* the turn's prompt (the `agent.turn` event carries `turn_id`).

### 5.3 Drain semantics and the events

`finish_turn` is the only drain point: when a turn settles and the queue is `idle` with a queued item,
the engine marks the first `sending`, calls `session/prompt`, settles `sent`, writes the **new turn id**
on the event, and emits `agent.queue` with `phase:"draining"`. A failed delivery emits
`agent.queue` with `phase:"halted"` + the adapter's error. **The UI never merges queue state locally**;
it re-reads the rows (or applies the event's full row list), which is the §6.3 improvement over the old
`meta.json` queue.

Three bounded events (payload clipped; a 10 000-char prompt is never re-copied whole):

- `agent.queue_updated` — `{items:[{id, position, state, chars, text(≤200), attempts, error(≤300)}],
  count, queued, failed, sent, max, phase, halted_reason}` after every change;
- `agent.queue_sent` — `{id, session, turn_id, chars, attempts}` when the drain starts the next turn;
- `agent.queue_failed` — `{id, session, error(≤300), attempts}` when a delivery fails.

(These are new `EventType`s; §15 proposes them under contract revision 6/7. The old names were
`queue.updated`/`queue.sent`/`queue.failed`; the rebuild's event vocabulary is `agent.*` per
`EventFamily::Agent`, so the wire names become `agent.queue_updated` etc. — the rename is in the
contract, not in the UI.)

### 5.4 The HTTP contract (engine `/v1`)

| method + path | body | success |
| --- | --- | --- |
| `POST /v1/agents/sessions/{id}/prompts` | `{text, queue?: bool, request_id?}` | idle: `201 {turn_id}`; busy + `queue:true`: `202 {queued:true, item:{id,position}, state:"queued", count, max}`; busy without queue: `409 agent_turn_active` |
| `GET /v1/agents/sessions/{id}/queue` | — | `200 {queue:{items, count, queued, failed, sent, max, phase, halted_reason}}` |
| `PATCH /v1/agents/sessions/{id}/queue/{item}` | `{text}` | `200 {item, queue}`; `404 agent_queue_item_not_found`, `409 agent_queue_item_in_flight`, `409 agent_queue_item_sent`, `400 agent_invalid_prompt`, `413 agent_prompt_too_long` |
| `DELETE /v1/agents/sessions/{id}/queue/{item}` | — | `200 {removed:{id,position,text,state}, queue}`; `404`, `409 agent_queue_item_in_flight` |
| `POST /v1/agents/sessions/{id}/queue/reorder` | `{ids:[…]}` | `200 {queue}`; `400 agent_invalid_reorder` when `ids` is not exactly the queued set |
| `POST /v1/agents/sessions/{id}/queue/{item}/retry` | — | `200 {started, item, queue}`; `409 agent_retry_backoff` only after repeated failures |
| `DELETE /v1/agents/sessions/{id}/queue` | — | `200 {cleared, queue}` — removes every item not being delivered |

The session view (`GET /v1/agents/sessions/{id}`) also carries the same `queue` block and `turn`
(`{active, id, stop_reason}`), so the composer can tell "a turn is running" without guessing — the old
engine's wire shape, kept because the panel's states depend on it.

### 5.5 The shell half: edit/undo/reorder as a view-model (from the upstream machine)

What the shell needs, taken from `queue/machine.rs` and simplified for ACP (which has no steer/requeue):

| concept | upstream | our shell |
| --- | --- | --- |
| an edit in progress | `State::Editing { edit: {id, loaded, stash} }` — the composer holds the row, the pre-edit draft is stashed | same; `Esc` restores the stash, `Enter` PATCHes and returns to the pre-edit draft |
| a mutation in flight | `State::Mutating { active: {attempt, operation, due}, pending }`, changes run **one at a time** in order | same; the strip disables the *acting* row only |
| edit while a change runs | `EditingWhileMutating` — "a row can be edited while one runs" | same, for `PATCH`/`DELETE` |
| a row the server confirmed gone | hidden for `GONE_SECS = 30` until the next sync | same: hide on success, re-show if the event does not confirm |
| a timed-out mutation | `MUTATION_TIMEOUT_SECS = 60`, then end "as it got" (`Stage::{Running, Committed, Settled}`) | same, with the engine's `409`/`404` as the authority |
| failed edit's words | merged back into the composer, never lost | same (`Effect::Merge`) |
| undo of a remove | `Effect::Merge` + `UNDO_DOUBT_SECS = 60` doubt window | same |
| reorder while rows move | rows keep their keys and positions until the whole rewrite settles | same; the engine's `reorder` is one transaction, so a settled reorder is atomic |
| steer / requeue / queue-first (`Alt+Enter`) | upstream operations | **not ported**: ACP v1 cannot insert a prompt mid-turn, so "steer" has no meaning; a second prompt is queue-then-drain by definition |

The point of stating the shell half here is that **the numbers and the rules are the upstream's**, and
they are copied rather than invented; the engine stays the source of truth for delivery (`sent`/`failed`),
so the two halves cannot disagree about whether a prompt was delivered.

### 5.6 What we deliberately do not port

- **The OpenCode protocol, its inbox API and `InboxItem`'s files/paths attachments** — ACP prompts are
  text + resource links; attachments are a v2/`embeddedContext` question.
- **The "steer" family** (no mid-turn insertion in v1).
- **A second retry loop**: the upstream's server retries; our engine's retry is explicit because a
  repeated `session/prompt` after an ambiguous failure could double a turn — with no idempotency key, the
  honest default is "ask", not "retry" (§5.2 rule 9).
- **UI-local queue state**: the panel never holds a queue it can lose (A3's whole point).

---
## 6. `codedon-mcp` — the dual-era MCP server on `rmcp` 3.12

### 6.1 The finding that deletes a subsystem (E126)

`mcp-server.md` documents a hand-built dual-era server, twice (Python `scaffold_mcp.py` and Rust
`fmtmcp`), including the era matrix, the `_meta` carrier on stdio, `-32022` with `supported`/`requested`,
`resultType:"complete"`, `ttlMs`/`cacheScope`, the refusal list, and the note that stdio has no header
layer so per-request `_meta` is the only version carrier. Every one of those is now **`rmcp`'s job**:

| capability the old repo hand-built | `rmcp 3.12.0` |
| --- | --- |
| `2026-07-28` modern era + `2025-11-25` and earlier | "implements the stable MCP **`2026-07-28`** specification while remaining fully compatible with the **`2025-11-25`** release and earlier versions" `[PAIR rmcp README]` |
| `server/discover` + legacy `initialize` in one process | `ClientLifecycleMode::{Initialize, Discover, Auto}` for clients; servers serve both by construction; `ProtocolVersion::{V_2026_07_28, LATEST, KNOWN_VERSIONS}` |
| `-32022 UnsupportedProtocolVersion` with `supported`/`requested` | built into version negotiation |
| `resultType:"complete"` on every modern result | emitted by the SDK per negotiated version |
| `ttlMs`/`cacheScope` on cacheable ops + client caching | server hints + a transparent client cache (`server/discover`, `tools/list`, `prompts/list`, `resources/list`, `resources/templates/list`, `resources/read`), `ClientCacheConfig` |
| `Mcp-Session-Id` never minted for modern; stateless Streamable HTTP | "serves the `2026-07-28` draft statelessly **automatically**: no `Mcp-Session-Id`, no standalone GET/DELETE stream"; `legacy_session_mode` controls only pre-2026-07-28 clients |
| standard HTTP routing headers | `Mcp-Method`, `Mcp-Name`, `Mcp-Param-*` (SEP-2243) emitted and validated once `2026-07-28`+ is negotiated; `x-mcp-header` on a tool argument promotes it |
| refusals with reasons (`tasks/*`, `subscriptions/listen`, `resources/subscribe`) | the *extensions* are implemented (tasks), so the refusal decision moves to us (§6.7) |
| one implementation, two transports | `transport-io` (stdio) + `transport-streamable-http-server` (a Tower service mountable on the engine's `axum` router) |
| tool schemas by hand | `#[tool]` / `#[tool_router]` with `schemars` → JSON Schema 2020-12 (the dialect MCP requires) |
| MRTR (`input_required`) not used | implemented; `call_tool` drives rounds automatically up to `DEFAULT_MRTR_MAX_ROUNDS = 10` |

The honest caveat: `rmcp` is an SDK, not a product. It gives us eras, transports, schemas and the
request router; **we** own the tool semantics, the caps, the refusal list, the instructions text, the
versioning of the tool surface, and the auth story on the HTTP mount (§6.4, §6.8).

### 6.2 Shape: a thin stdio binary and an engine route, one implementation

- `crates/mcp/` (package `codedon-mcp`, lib + bin): the **tool/resource definitions and handlers** —
  every handler is a call into the engine's `/v1` API through the generated client (`codedon-api`), never
  a direct `codedon-core`/`codedon-agents` call. That is what makes the stdio binary a *thin client*
  (§6.7's rule: "stdio spawned by agents; a thin API client") and keeps the crate graph acyclic.
- `codedon-mcp` (bin): `stdio` server over the engine client; launched by an MCP client with
  `command`/`args`/`env` (`CODEDON_ENGINE_URL` + token path resolution: `engine.json`, or the same
  discovery the CLI uses). It fails closed: no engine → one actionable error on stderr and exit 3, never a
  half-working tool list.
- `codedond` mounts the **same** lib at `POST /v1/mcp` with `StreamableHttpService`, behind the step-3
  middleware (loopback Host/Origin allow-list + bearer token).
- `POST /v1/mcp/verify` (engine): spawns the **real stdio binary**, runs `initialize` →
  `server/discover` → `tools/list`/`resources/list`/`resources/templates/list`, and reports the counts,
  the negotiated revision and the measured latency. "The server loads" becomes evidence, not a promise
  (the old panel's verify row, kept).

### 6.3 The era matrix, as this server implements it

| | legacy (`2025-11-25` and earlier) | modern (`2026-07-28`) |
| --- | --- | --- |
| how the client selects it | `initialize` handshake (or any request without `_meta`) | `params._meta["io.modelcontextprotocol/protocolVersion"] = "2026-07-28"` + `io.modelcontextprotocol/clientCapabilities` on **every** request |
| discovery | `initialize` → `serverInfo`/`capabilities` | `server/discover` (servers MUST implement) → `supportedVersions`, `capabilities`, `instructions` |
| result wrapper | `{content, tools, resources}` | `{resultType:"complete", …}` + `_meta["io.modelcontextprotocol/serverInfo"]` |
| cacheable ops | none | `ttlMs` + `cacheScope:"public"` on discover/lists/reads |
| unknown version | n/a | `-32022` with `data.supported`/`data.requested` |
| missing required `_meta` | n/a | `-32602` (malformed), never a panic |
| stdio | handshake once | per-request `_meta` is the only carrier (no header layer) |
| HTTP | `Mcp-Session-Id` (legacy session mode on) | stateless by default; `Mcp-Protocol-Version` header mirrors the body |
| tool payloads | identical | identical — only the wrapper differs (the finding the old repo used to migrate safely) |

**Decision: `legacy_session_mode` stays ON** for the HTTP mount. Modern clients are stateless either way;
a 2025-era client that *expects* a session id gets one. The cost is a `LocalSessionManager` map and a
little state; the benefit is that the "split era" agent population is served by configuration, not by a
second server (the reason the old repo kept dual-era at all).

### 6.4 Authentication, consent and the HTTP mount

- **Auth = the engine's own token.** `POST /v1/mcp` accepts `Authorization: Bearer <token>` from
  `engine.json`; no token → 401 (before any MCP bytes are read); a foreign `Origin` on the HTTP mount →
  403, exactly like every other mutating `/v1` route (§2.3). `rmcp`'s `auth` feature (OAuth 2.1 server
  metadata, `oauth2`, `reqwest`) is **not enabled**: this is a loopback server for local agents, and OAuth
  to yourself is a dependency, not a control (E128).
- **Roots are advisory; registration is consent.** An MCP client's `roots` never widen what codedon
  serves: only workspaces the user registered resolve, and a tool naming an unregistered root is
  `-32602 agent_root_not_registered`. This is the old `--read-root`/`--write-root` discipline expressed in
  the product's own registry.
- **No privilege widening.** Every mutating tool runs through the same policy the UI uses; an agent
  cannot approve its own `computer_*` action, cannot change a session's policy through MCP, and a
  permission-gated operation returns `-32602 agent_policy_denied` with the reason.
- **Errors are results where the model must read them.** `rmcp` distinguishes tool-level errors
  (`CallToolResult::error` → the client renders the content) from protocol errors (`McpError` → opaque).
  Rule: *bad arguments / policy refusals / missing resource* are tool errors with a sentence the model can
  act on; *cannot route the request at all* (unknown tool, malformed frame, unsupported version) is a
  protocol error. The old server's `tool_errors_as_results: true` is the same decision.

### 6.5 The tool surface (`tools/list`, deterministic, digest-pinned)

**21 tools** at step 10, namespaced; every one is read-only unless marked, and the MCP annotations say so
(`readOnlyHint`, `destructiveHint`, `openWorldHint`), because annotations are the only consent signal a
client sees before calling.

| namespace | tool | read-only | what it does (caps) |
| --- | --- | --- | --- |
| workspace | `workspace_list` | ✓ | registered workspaces (ids, roots, trust) |
| workspace | `workspace_get` | ✓ | one workspace + its open/session/index state |
| workspace | `workspace_register` | — | register a root the user chose out-of-band; `destructive:false`, requires trust |
| files | `files_list` | ✓ | one directory level, `ignore`-filtered (≤1 000 entries) |
| files | `files_stat` | ✓ | size/mtime/digest/sensitive flag |
| files | `files_read` | ✓ | ≤4 MiB, line window, UTF-8 with a truncation flag |
| files | `files_search` | ✓ | FTS5 content or symbol search, top-50, `indexed_at` in the result |
| files | `files_replace` | — | **dry-run by default**; a batch of exact-match replacements with `base_digest` per file; `apply:false` returns the diff it *would* write |
| git | `git_status` | ✓ | branch, staged/unstaged/untracked (argv only) |
| git | `git_diff` | ✓ | unified diff for a path/commit range, ≤1 MiB, hunk ids |
| git | `git_stage` | — | argv-only `git add` of explicit paths |
| git | `git_commit` | — | argv-only commit with a message; refuses empty/oversized, never amends |
| terminal | `terminal_list` | ✓ | `codedon-terminald` sessions with workspace tag, kind (shell/agent/app), state |
| terminal | `terminal_read` | ✓ | bounded tail + cursor, `truncated`/`lost bytes` honest, alt-screen flagged |
| terminal | `terminal_send` | — | writes text; returns `input_accepted`, **never** `turn_started`; refuses a permission/confirmation menu (`agent_prompt_blocked`) |
| terminal | `terminal_wait` | ✓ | waits for `exit`/`idle`/`attention` with a bounded timeout |
| agents | `agents_sessions` | ✓ | ACP sessions (state, harness, policy, tier, queue counts) |
| agents | `agents_prompt` | — | queue or send a prompt; same routes and caps as the UI |
| agents | `agents_cancel` | — | cancel the turn / halt the queue |
| agents | `agents_queue` | ✓ | the queue rows (the engine's rows, verbatim) |
| doctor | `doctor` | ✓ | the engine's `doctor` facts (versions, schema, watchers, index, sessions) |

Not listed at step 10, and *why* is part of the surface: `receipt_*` (Phase 2 — the receipt crate lands
first; listing a tool the build cannot honour is the one thing the old server never did), `computer_*`
(Phase 2 driver), `library_*` (library build only).

**Count and versioning rules.** The tool list has a **golden digest** in the contract fixtures; the
server's `instructions` string names the build and the server version; adding a tool is additive
(a client re-lists), **removing or renaming one is a breaking change** that bumps the server's minor
version and is called out in `contract/v1/CHANGELOG.md`; `tools/list` is **not paginated** (21 tools in
one reply is smaller than a cursor protocol would be — the old server's measured choice, kept), and
every name is stable text the model has seen before.

### 6.6 Resources and templates

| URI | kind | mime | contents |
| --- | --- | --- | --- |
| `workspace://overview` | static | `application/json` | roots, trust, open sessions, index state, counts |
| `doctor://report` | static | `application/json` | the `doctor` facts |
| `settings://schema` | static | `application/json` | the settings JSON schema (so an agent can propose valid settings) |
| `session://{id}` | template | `application/json` | one session's row + queue + tier + last turn |
| `session://{id}/events?since=` | template | `text/plain` (JSONL) | the transcript tail (bounded, `truncated` flag) |
| `file://{ws}/{path}` | template | by extension | one text file, confined + ≤256 KiB, binary refused |
| `receipt://{id}` | template (Phase 2) | `application/json` | the receipt + its verdict (not listed until receipts land) |

Three static + three templates at step 10 (three and **four** once `receipt://{id}` lands in Phase 2).
The old panel's "5 static / 4 templates" count is **not** reproduced at step 10 — the rebuild's tool
surface is namespaced and the resource set is smaller on purpose (a resource must be addressable and
bounded, not numerous); the count that matters is the one `POST /v1/mcp/verify` prints and the contract
golden pins. Resources are **read-only and state-free**: a `resources/read` never starts a job, writes a
file, or changes a session.

### 6.7 Refusals: the list, and the tasks decision (E127)

| request | answer | why |
| --- | --- | --- |
| `resources/subscribe`, `resources/unsubscribe` | `-32601` + "this server has no per-resource change stream; poll `resources/read` or use the `terminal_*`/`agents_*` tools" | the engine's event bus is workspace-level, not resource-level; promising a subscription we cannot key is worse than refusing |
| `subscriptions/listen` (the `2026-07-28` replacement) | `-32601` + the same reason | same |
| `tasks/get`, `tasks/update`, `tasks/cancel` | `-32601` + "this server does not declare the `io.modelcontextprotocol/tasks` extension; no tool exceeds its own timeout" | the extension is **not advertised**; `rmcp` can serve it, but no step-10 tool blocks past its deadline. See the decision below |
| unknown tool / malformed args | `-32602` | the model must be told, not given a fabricated result |
| mutating tool with a refused policy | tool error `agent_policy_denied` with the reason | the model can retry with a narrower request |

The tasks decision, stated plainly: `rmcp` implements the extension (`TaskManager`, `CreateTaskResult`,
`resultType:"task"`). Step 10 does **not** advertise it — `files_replace` dry-run, `git_commit` and
`terminal_wait` all have bounded, synchronous semantics. The first tool that genuinely needs it (a
verify/receipt pipeline that runs tests, or `computer_*`) adopts `TaskManager` and *then* the three
`tasks/*` methods move from "not declared" to "implemented", with a gate case. This is a deliberate
change from the old server's blanket refusal: the refusal is now about the declared capability, not about
an unimplemented method — which is the spec-correct way to say "not here yet".

### 6.8 What changes against the old server

| old | new | why |
| --- | --- | --- |
| two implementations (Python + Rust `fmtmcp`) | one `codedon-mcp` lib, two transports | `rmcp` removed the reason for a second server |
| hand-written `_meta` era detection | negotiated by `rmcp` | fewer places to get the version wrong |
| `tasks/*` refused because unimplemented | not declared; `rmcp`-ready | honest and future-proof |
| 17 tools (Python) / 21 (Rust, per the newer docs) | 21 tools, namespaced, annotations | the agent surface is the product's, not the library's |
| tool list hand-maintained | golden digest + `instructions` version | a tool surface is a contract |
| `--read-root`/`--write-root` flags | registered workspaces + policy | consent lives in the product's registry |
| verify = Python spawn | verify = real stdio binary round-trip | the evidence is the same protocol the agent uses |

---

## 7. Sandbox, containment and the tier that can be claimed

### 7.1 The constraint that decides the design (E130/E131)

Two repository facts decide this section before any crate is considered:

1. **`[workspace.lints.rust] unsafe_code = "forbid"`** — and `forbid` is *not* overridable by an inner
   `allow`. Every Windows sandbox primitive (AppContainer profile creation, `SECURITY_CAPABILITIES`,
   `CreateProcessW` with an attribute list, ACL mutation) is `unsafe` FFI. Therefore **AppContainer cannot
   live in a workspace crate**, full stop: it is either an out-of-workspace helper binary (its own
   manifest, its own documented `unsafe` justification — the old repo's `tools/sandbox-spawn` shape), or
   `codedon-platform`'s opt-out crate that the workspace comment already anticipates ("Crates that
   genuinely need unsafe code (e.g. the platform crate, step 12) will opt out of the workspace lints
   explicitly in their own manifest and carry a documented justification").
2. **`deny.toml`'s `[graph] targets` are `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` only** —
   so Linux-only mechanisms (`landlock`) are dead weight in a shipped graph (E131), and the sandbox
   story is exactly two platforms.

### 7.2 The tier table (what the contract reports per session)

`tier` is a string on the session row and in the event, and it is **derived from the probe, not from
configuration**:

| tier | name | filesystem | network | process limits | platforms | shipped at step 10? |
| --- | --- | --- | --- | --- | --- | --- |
| `t0` | `unconfined` | none (the agent edits the real tree) | open | none | all | **yes** (explicit choice) |
| `t1` | `staged` | engine `fs/*` gate + the adapter's `cwd` is a staged copy; apply/discard explicit | open | none | all | **yes** (default for `read-only`/`workspace-write`) |
| `t2` | `staged+limits` | as t1 | open | Job Object: `ActiveProcessLimit`, job/process memory, per-process CPU, kill-on-close | Windows; macOS: `rlimit` best-effort | **yes** |
| `t3` | `staged+limits+nonet` | as t2 | **denied** | as t2 | Windows AppContainer helper / macOS `sandbox-exec` | **no** — step 12 helper; the tier row exists and says `available:false` with the reason |
| `t4` | `kernel-jail` | ACL/entitlement confinement of the adapter itself | deniable | OS | Windows AppContainer FS ACL / macOS App Sandbox | **no** (Phase 2/step 12) |

The contract carries `{tier, backend, capabilities:{fs, network, process_limits}, limitations:[…]}` and
the UI paints all four. A session whose requested tier is unavailable **runs at the lower tier and says
so** — it never fails closed into "we sandboxed it" and never silently widens.

### 7.3 Windows: Job Objects now, AppContainer as a named artifact

**What ships (t2)**: `win32job 2.1.0` with
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (the real guarantee: closing the job handle — session close,
restart, engine shutdown — terminates the tree), `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`,
`JOB_OBJECT_LIMIT_PROCESS_MEMORY`/`JOB_OBJECT_LIMIT_JOB_MEMORY`, `JOB_OBJECT_LIMIT_PROCESS_TIME`. The
documented race (assignment happens just after `CreateProcess`) is recorded per session; if the job
cannot be created the spawn still happens and the limitation is recorded — the engine does not claim
limits it did not apply (the old measured behaviour, kept). What a job object **cannot** do: restrict the
filesystem or the network — a job has no path or socket policy. That sentence goes in the UI's capability
line, not a footnote.

**What is deferred (t3/t4)**: a helper binary `tools/codedon-sandbox-spawn` (own `Cargo.toml`, not a
workspace member, `windows 0.101.0` with the six namespaces, `unsafe` documented per block) that:
creates/derives the AppContainer profile (`codedon.sandbox` — the SID is derived from the name, so it is
stable), grants exactly one inheritable ACE on the stage (read+execute for `read-only`, modify for
`workspace-write`) and read/execute on the adapter + interpreter dirs, launches with **an empty
capability list** (so the kernel refuses sockets with `WSAEACCES`/10013 and DNS), inherits the three stdio
pipes, writes a `--report <path>` JSON receipt (SID/profile/pid/policy/network/ACL/exit), revokes the
workspace grant on exit and keeps read grants until the session closes. The old repo measured all of it
(`outside_write_os: deny`, `network: deny`, `stdout_exit: captured`), including the two hard limitations
that must be re-measured before shipping: **drive roots are not readable** (Node's `realpathSync` walks to
`C:\`, so the helper needs a `NODE_OPTIONS` realpath shim plus redirected `HOME`/`TEMP`) and **a global
npm install under `Program Files` is not readable** (the adapter must be installed under a granted dir —
which the registry already does: `<data>/tools/agents`).

Why not step 10: it is a signed, ACL-writing, FFI binary on the critical path of the *agent* step; it is
`codedon-platform`'s job (§3.1 lists it there), and the old repo's own live receipt shows the real
blocker — the Claude adapter's `session/new` could not complete inside the container because its SDK
child deletes `NODE_OPTIONS` and dies on `lstat 'C:\'`. Shipping t3 means shipping that investigation.

### 7.4 Limits (per policy, enforced where the tier can)

| limit | `read-only` | `workspace-write` | `full` | enforced by |
| --- | --- | --- | --- | --- |
| processes in the job | 32 | 64 | 128 | Job Object (`t2`+); documented as unenforced on `t1` |
| job memory | 2 GiB | 4 GiB | 8 GiB | Job Object |
| per-process CPU time | 30 min | 60 min | none | Job Object (ends the process) |
| turn clock | 30 min | 30 min | 30 min | engine |
| pending-permission deadline | 10 min | 10 min | n/a | engine (answers `cancelled`, audits) |
| `fs/*` write | 1 MiB | 1 MiB | 1 MiB | the gate (always) |
| staged tree | 200 MiB / 50 000 files | same | n/a | stage creation |
| sessions per workspace | 4 | 4 | 4 | registry (`agent_session_limit`) |

The numbers are the old engine's (`§1.13`) with the memory/CPU values that its probe measured; they are
candidate values for step 10's gate to confirm or adjust, and each appears in the `/v1/agents/limits`
payload so a client never guesses.

### 7.5 macOS

- **No kernel jail at step 10.** The honest position from §6.4 stands: staged copy + `fs/*` + `rlimit`
  best-effort, and the UI states the tier.
- **`sandbox-exec`** is deprecated but present on current macOS; a generated SBPL profile can express
  write-only-the-stage and `(deny network*)`. Step 10 **probes** `sandbox-exec` + a trivial profile at
  startup, records `available:true/false` and the measured result, and only then may a session be labelled
  `t3`. `[UNVERIFIED on macOS 26 — §18]`
- **App Sandbox entitlements** are not available to this product shape (the app needs arbitrary
  user-chosen folders; App Sandbox is a distribution constraint, not a per-session tool). Recorded as
  rejected, not deferred.
- **No `unshare`-style network namespace** without entitlements; the only network denial available is
  SBPL's `(deny network*)`, which is a per-process policy the child can be launched under.

### 7.6 The probe: measured evidence instead of a claim

`POST /v1/agents/probe` (cached 10 min per tenant/stage/backend/policy, audited) runs bounded probe
commands and records what happened:

| observation | expected | how |
| --- | --- | --- |
| `stage_write` | allow | write/read/remove a file inside the staged tree |
| `outside_write_engine` | deny | the engine's own staged resolver, asked about `<tmp>/outside-probe` |
| `outside_write_os` | deny (`t3`) / `record` (`t1`,`t2`) | a child under the backend attempts the same write; the probe reports whether the file appeared |
| `network` | deny only when the backend can deny **and** a plain control connection worked; else `record` | a child connects to `1.1.1.1:80` with a 2 s timeout |
| `process_limit` | limited | a child tries to start `limit+3` processes |
| `memory_limit` | record | a child allocates a quarter of the cap |

Each row is `{id, expected, observed, pass, detail}`. **A `pass:true` on `record` means "recorded
honestly", not "contained"** — the old probe's wording, kept because it is the distinction the product
must never blur. The tier is computed from the rows, so a backend that regresses (a macOS update removes
`sandbox-exec`) downgrades the tier automatically instead of lying.

### 7.7 Staged copies

- Creation: a git **worktree** when the workspace is a clean git repo (fast, cheap diff), else a bounded
  copy (200 MiB / 50 000 files), under `<data>/stages/<stage-id>/tree`.
- The adapter's `cwd` and the `fs/*` root is the **stage tree**; the session's `root` (the trusted
  workspace) is recorded for diff/apply.
- `diff` = the stage's changes; `apply` = write them to the real root through the step-5 atomic writer
  (refuses while a turn is active, `agent_turn_active`); `discard` deletes the stage.
- Idle reap discards (**never** applies) a stage unless `keep_stage` was requested. A failed start rolls
  the stage back. The real root is never the session's `cwd` for a staged session — that is the whole
  containment.

### 7.8 What the policy means (the sentence that must stay true)

The three policies are a **consent gate in front of the adapter's own permission system**, plus — on a
staged session — a **real filesystem boundary for engine-mediated `fs/*` calls**, plus (at `t2`) **OS
process limits**. They are **not** a kernel jail around the adapter: an adapter that writes files with its
own APIs is constrained only by the OS backend the tier names, which at step 10 means "it is not". The UI
says exactly that, per session, with the backend badge and the probe table, and the falsifier is a
measured probe row that disagrees with the badge.

---

## 8. Receipts: the evidence this step can actually produce

### 8.1 What is being integrated (unchanged from `receipt-design.md`)

`receipt/1` is `{schema, id, created_at, tool, workspace, subject, task, claim, evidence[], baseline,
provenance, verdict, limitations, signing, links}` with:

- **five verdict states, derived, never authored**: `verified`, `partial`, `unverified`, `contradicted`,
  `unassessable`;
- **coverage/independence/freshness/contradictions/admissibility** facts, not a score;
- **nine rules** (prose is never evidence; admissibility precedes status; contradiction dominates;
  coverage ceilings; independence floor per kind; ≥3 agreeing runs for stochastic checks; closed reason
  vocabulary; waivers never promote; **no probability field**);
- **five evidence tiers** T1 independent producer, T2 verifier re-run, T3 human re-run, T4 agent-reported
  with artefacts (proves a command ran; caps the claim), T5 agent prose (never evidence).

The rule this step must not break: **an agent turn is T4 at best.** The transcript proves a turn
happened and what the adapter *said*; it never proves the claim is true. The receipt records it as
evidence with `producer.role: "agent"` and the verdict engine's independence floor does the rest.

### 8.2 Evidence sources, and what each is worth

| source (this step) | `evidence[].kind` | tier | what it proves | what it does not |
| --- | --- | --- | --- | --- |
| ACP turn: prompt digest, `stop_reason`, tool calls, tool outputs, permission decisions | `agent_turn` | **T4** (T5 for the assistant's prose) | a turn ran, what the adapter reported, what the user approved | that any claim in the assistant's message is true |
| permission decisions from the bridge | folded into `provenance.approvals[]` | — | who approved which action, under which policy hash, at what time | that the action was correct |
| `codedon-terminald` session: argv, cwd, exit code, output digest, duration | `command` | **T3/T4** | a command ran in a real terminal and exited N | that it tested the right thing |
| job runner (step 5b): cargo test/check output, counts, exit code | `test`/`build` | **T2** (the engine re-runs the pinned suite) | the suite passed on this artefact | anything the suite does not cover |
| computer-use driver (Phase 2): action log + screenshots + UIA tree digest | `ui_action` | **T3** | the driver observed the app in this state | that a human would call it correct |
| baseline capture (pre-change check results) | `baseline[]` | — | what was already true before the change | — |
| human acceptance/waiver | `approval` | — | a human decided | never promotes the state (rule 8) |

### 8.3 The ACP turn evidence record

```json
{ "id": "ev_turn_3", "kind": "agent_turn", "status": "passed",
  "producer": { "role": "agent", "id": "claude-code-acp@0.16.2" },
  "agent": { "session": "sess-…", "harness": "claude-code", "policy": "workspace-write",
             "tier": "staged+limits", "adapter_version": "0.16.2" },
  "turn": { "id": "turn-3", "started_at": "…", "ended_at": "…", "stop_reason": "end_turn" },
  "prompt_sha256": "…", "transcript": { "path": "agent-sessions/sess-…/events.jsonl",
                                        "lines": 214, "sha256": "…" },
  "tool_calls": [ { "id": "tc-7", "kind": "edit", "title": "Edit src/lib.rs",
                    "status": "completed", "locations": ["src/lib.rs"],
                    "permission": { "request_id": "pm-4", "decision": "allow_once",
                                    "policy_sha256": "…", "nonce": "…" } } ],
  "changed_paths": ["src/lib.rs"], "attribution": "heuristic" }
```

`status` is normalised from `stop_reason` (`end_turn|max_tokens|refusal` → `passed`; `cancelled` →
`not_run`; `error` → `errored`) — the adapter's vocabulary mapped, never invented (§6.2's rule applied to
receipts). `changed_paths` carries `attribution: "heuristic"` because the agent runs as the user (§4.10):
the receipt must not claim the session made a change it merely ran alongside.

### 8.4 Approvals, independence, and the one thing ACP gives us

`provenance.approvals[] = [{action, approver, decision, policy_sha256, nonce, at}]` is the **only**
causal record in the whole chain: the engine, not the adapter, answered the permission request, so it can
say *what was approved, by whom, under which policy hash, with which nonce*. That binds an approval to
action parameters instead of prose (§6.4's decision), and it is what makes `contradicted` reachable for
"the user denied this, yet it happened" (a `deny` followed by a changed path the adapter's own write APIs
caused is at best `unassessable` with `UNDERCUT_BY_DENIAL`, and the verdict engine's admissibility step
must drop the affected evidence).

`independence` is computed from producers: a receipt whose only positive evidence is the agent's own turn
(`distinct_sessions: 1`, all `role: "agent"`) can never exceed `partial` (rule 5). A receipt from a
re-run suite plus the agent's turn can be `verified` only if the suite is the oracle and the agent did not
edit it (`test_files_touched_by_producer: false`).

### 8.5 Signing and export: what can honestly ship (E135)

| layer | decision | why |
| --- | --- | --- |
| default | **unsigned receipts are valid** (`signing:{profile:"unsigned", status:"unsigned"}`) | a local tool's first job is to be useful offline; pretending unsigned receipts are worthless would break the workflow |
| v1 signing | **`minisign`** (`minisign 0.10.0` sign / `minisign-verify 0.3.0` verify): the receipt file's **stored bytes** are signed, `signing = {profile:"minisign", public_key, key_id, signature_b64, signed_at}` | it is the same key family §9.5 already uses for the updater manifest, it is offline, it is one file, and the signed payload is exactly what is stored (no canonicalisation of floats, no re-serialisation drift) |
| export | **in-toto Statement v1 + DSSE envelope**, hand-rolled (~60 lines): `{_type:"https://in-toto.io/Statement/v1", subject:[{name, digest:{sha256}}], predicateType:"https://codedon.dev/attestation/task-receipt/v1", predicate:<receipt>}` in a DSSE `{payloadType, payload(b64), signatures:[{keyid,sig}]}` with the PAE exactly `DSSEv1 <len(type)> <type> <len(payload)> <payload>` | the formats are stable and tiny; `in-toto 0.4.0` is stale and `dsse 0.1.7` is 0.1.x on the signing path |
| **never** | SLSA **VSA `PASSED`** unless `verdict.state == "verified"`; otherwise export SVR `properties[]` | a VSA is a claim about a policy verdict; emitting it from `partial` would be the exact dishonesty the receipt exists to prevent |
| deferred | **Sigstore/cosign keyless** (`sigstore 0.15.1`, Apache-2.0) | needs network + OIDC + TUF root updates; buys transparency the app cannot verify offline. Trigger: the first receipt a third party must verify without trusting the user's key |
| deferred | SSH/git signature profile (`ssh-key 0.6.7`) | a developer's `~/.ssh` key is the second most likely key; the format is git's `gpg.format=ssh` signature over the payload; add when someone asks to verify with `git verify-commit`-adjacent tooling |
| verification | **offline, from the receipt's own bytes**: verify the signature, then **re-derive the verdict** from the unsigned evidence fields and the subject digests; a stored verdict that differs from the derived one is a **`contradicted`/malformed** receipt | "a signature proves who authored it, not that it is correct" (`receipt-design.md`'s own sentence) |

### 8.6 What ships in step 10 vs Phase 2

- **Step 10** (this step's scope): the evidence *sources* — ACP turns, permissions/approvals, terminal
  sessions, jobs — and the **draft** a session produces (`evidence` records written to the receipt store's
  `evidence` staging area), plus `codedon-receipt`'s pure model/verdict engine if step 10's gate budget
  allows it. §14 puts "receipts wired to real evidence sources" in **Phase 2**, so the honest scope is:
  *the engine writes evidence drafts and the queue/turn/permission rows they come from; the receipt
  surface, verdict display and signing UI are Phase 2.*
- **Phase 2**: `codedon-receipt` crate + `receipt_*` MCP tools + `POST /v1/receipts/*` + the receipt
  panel + minisign signing + in-toto export + the eight fail-closed verdict tests.
- **Never**: a numeric confidence, an agent-authored verdict, a "verified" badge from prose (rule 9 and
  the grep guard in `receipt-design.md` §Acceptance tests #7).

### 8.7 `codedon-receipt` crate shape (Phase 2, decided now so the evidence lands right)

Pure crate (§3.2 rule 5): `model.rs` (receipt/1 types, `deny_unknown_fields`), `verdict.rs`
(`derive(&Receipt) -> Verdict`, the nine rules as explicit steps), `admissibility.rs` (undercutters:
edited tests, changed suite hash, added skips, artefact mismatch, stale), `reason.rs` (closed code
vocabulary), `export.rs` (in-toto Statement + DSSE PAE + the VSA guard), `sign.rs` (minisign via a trait
so tests do not need a key). Tests: the **8 fail-closed cases** + the accept case, table-driven; a
property test that no input path produces `verified` without an independent positive producer; a golden
for the DSSE PAE bytes.

---

## 9. The agent UI: view-models over engine truth

### 9.1 Surface inventory

| surface | contents | state source |
| --- | --- | --- |
| session rail | sessions (title, harness, state chip, policy chip, tier badge, uptime, queue count), new-session picker (detected harnesses + versions + install state), folder picker, policy + sandbox selectors, **Start session** | `/v1/agents/sessions`, `/v1/agents/harnesses` |
| transcript | rows per §9.2; applied-seq indicator; drop/gap note; "N ignored"; autoscroll + jump-to-latest | `GET …/events?since=` (1.2 s poll) or the SSE `agent.event` stream |
| tool cards | kind glyph, title, status pill, locations, **Open** (resolves the session's folder to a registered root and opens the file at its line) | `session/update` → row model |
| plan | one checklist replacing in place (`4/4 done`) | `plan`/`plan_update`/`plan_removed` |
| permission cards | tool title + kind, target paths, category, three answers; queue badge for multiple | `agent.permission` events + `POST …/permissions` |
| queue strip | engine rows, edit/reorder/remove/retry/clear, halted reason | `GET …/queue` + `agent.queue_*` events |
| composer | multiline, Enter sends / Shift+Enter newline, counter (`0 / 8000` direct, queued cap 32 000), Cancel turn, **Queue** vs **Send** | the session view's `turn.active` |
| children | capsule per announced `subagent_update` (label, state, cost when reported) | `session/update` |
| annotations | pin list on diffs/terminal ranges, resolve, "send notes to agent" (one batched prompt) | annotations table + review diff |
| receipts | Phase 2 | — |

### 9.2 The view-model: engine rows, closed row kinds, no local merges

Three rules that are the whole architecture of the panel:

1. **The engine is the source of truth for every durable fact** (sessions, queue, permissions, turns,
   annotations). The panel keeps only *projection* state (applied seq, open tool cards, collapsed
   thoughts) and never a second copy of a queue or a permission decision. A reload re-reads and looks
   identical — the old panel's rule, kept (§6.3's reason for the separate queue table).
2. **The row model is a closed set**: `message`, `thought`, `tool`, `plan`, `child`, `notice`, `compact`,
   `status`, `error`, `unknown-count`. The `sessionUpdate` → row-kind mapping is a pure function with a
   table test per variant (including every `Other*`), so an adapter's new update kind degrades to
   `unknown-count`, not to a fake bubble.
3. **Dedupe by `seq`**: every event carries `seq`; the transcript keeps the highest applied seq, sorts a
   page before applying it, discards duplicates at or below the cursor, and sends the cursor back as
   `?since=`. A `gap:true` meta (or an SSE `Gap` frame) resets the projection and re-reads from the first
   available seq — **the panel never stitches a transcript across a gap silently**.

### 9.3 Transcript rules (ported, because each was a bug)

- Consecutive `agent_message_chunk` text extends one bubble; a thought stream is separate and **collapsed
  by default** (`▸ thought · 106 chars hidden`), expandable.
- Adjacent text blocks join **without a separator** (a protocol rule, not taste).
- `tool_call_update` correlates by `toolCallId`, falling back to the newest still-open card; a final
  status is never moved back to `pending`.
- The transcript keeps the newest **400** rows and paints `… N older entries dropped by the transcript
  ring`; one merged stream over 24 000 chars is cut with `… (stream truncated)`; unknown kinds are counted.
- Autoscroll follows only while the reader is at the bottom; scrolling up stops following and shows
  **Jump to latest · N new** (cleared on jump).
- Status lines (`— idle · end_turn`) and error rows are rows like any other; an error is never a toast
  that disappears.
- **Tool titles, session titles, command/config names are plain text** (render as text, not Markdown);
  **plan entry contents and (schema 1.21.2+) permission/command/config descriptions may be Markdown**
  `[PAIR protocol-v2.md]` — one renderer with a `kind: text|markdown` flag, not two.

### 9.4 Permission cards: keyboard isolation and no invented grants

- The card shows the tool title + kind, its target paths, the requested category, and exactly the options
  the adapter offered: **Allow once (A)**, **Always allow this tool (⇧A)** (only when an `allow_always`
  option exists *and* an answer can be remembered, i.e. not `full`), **Deny (D · Esc)**.
- The answer sent is the **`optionId` the adapter offered** for the chosen kind — the engine picks it, the
  panel sends `{request_id, decision}` and never constructs an option id.
- **A/⇧A/D/Esc act only while the composer is not focused**, so typing "a" in a prompt can never approve
  a tool (the old panel's tested rule).
- Multiple pending requests queue in arrival order with an `N queued` badge; the answer is sent once and
  the card is removed locally; the engine's follow-up event (settled decision) paints a status line, not a
  re-enqueued card.
- **`read-only` explains itself and still allows one override**: the card paints the deny reason, withholds
  "always allow", and offers **Allow once (override)**; the next request asks again.
- A card answered after the session closed reports the engine's `agent_session_closed`, never a fake
  success.
- **`unavailable`** (no answerer) is a state the view can show when the panel is gone; the engine blocks
  until the turn clock or cancel.

### 9.5 Policy and tier honesty in the UI

- Three policies in plain language (read-only / workspace-write / full), and a **persistent,
  non-dismissible** local-process banner whose sentence names what is enforced: *"a staged copy contains
  engine-mediated writes; process limits are best-effort; network access is open at this tier."*
- The **tier badge** comes from the engine (`t1 staged`, `t2 staged · job limits · network open`, …) and
  the probe table is one click away; a failed probe paints the failure, not a green dot.
- The backend badge is never a guess: `available:false` rows say why (helper not built, `sandbox-exec`
  missing) and starting a session at the requested-but-unavailable tier tells the user the tier it
  actually got.

### 9.6 Queue strip and composer

The strip's rows are the engine's (`GET …/queue` + `agent.queue_*`), with a header count
(`1 queued · 1 failed`), the halted reason, and per-row actions: **Edit** (loads the prompt into the
composer with the draft stashed; Enter saves with `PATCH`, Esc restores), **↑/↓** (rewrites positions),
**Retry** on a failed row, **Send now** on a queued row (disabled while a turn runs, with the reason as
the tooltip), **Remove**, **Clear**. Behaviour (the §5.5 machine): one mutation at a time, an edit can run
while another row mutates, rows confirmed gone stay hidden ≤30 s, a failed edit's words merge back into
the composer.

Composer: while a turn runs, Enter shows **Queue** and sends `{text, queue:true}`; a hint says the prompt
sends after the current turn; Cancel turn is separate. When idle the button is **Send**.

### 9.7 Children, plans, compaction, notices

- A `subagent_update` creates/updates a **capsule**: label, state, working dirs, and cost when reported;
  the child's own updates are attributed to it by `sessionId`. **Nothing is shown for a harness that does
  not announce children** (A4) — no inference from tool names, ever.
- A plan is one interactive-dismissible checklist (markdown allowed in entries), replacing in place;
  `plan_removed` removes it.
- A compaction row says what was compacted (and is *not* replayed — it is historical).
- A notice row is a notice: it never masquerades as an assistant message.

### 9.8 Annotations

Pins on diff hunks / file ranges / terminal ranges with `{path, content_hash, context_before/after}`;
re-resolved on open (a shifted line is re-anchored, an edited-away anchor is marked **stale**, not silently
moved); a resolved flag; one **Send notes** action builds **one** prompt from every unresolved note (so it
becomes a queue item with delivery state and a receipt). The review surface is the existing Git diff — no
new merge UI (the old product's review loop was deliberately the Git one).

### 9.9 Testing the panel

- **Vitest** for the pure view-model: row-kind mapping (every `sessionUpdate`), seq dedupe/sort, tool-card
  correlation, queue mutation ordering, permission option selection, transcript caps, jump-to-latest,
  annotation re-anchoring.
- **Playwright** with the command layer mocked: an aria snapshot of the panel (rail + transcript + card +
  composer), a permission card keyboard matrix (A/⇧A/D/Esc while composer focused and not), a queue strip
  edit/reorder, and a `gap` resync. No real engine, no real adapter.
- **Fake-driven end-to-end** (the engine half): the `--fake-acp` adapter through the real engine, recorded
  as an `ide-agent-*` capture with fixture-labelled screenshots (the old repo's approach: labels make it
  impossible to mistake a fixture for a live model turn).
- **A11y**: the permission card is a dialog with a labelled title and a described body; focus is trapped
  in the card; Esc denies; the transcript is a `log` region with a polite live region for new rows only
  while following (announcing 400 rows on reload is not a11y).

### 9.10 What is not in step 10

The receipt surface (§8.6: Phase 2), the computer-use surface (§7.2 Phase 2), subagent **creation**
(only rendering is in scope — creating children is orchestration and belongs to a later workflow
feature), and multi-workspace session orchestration (the registry is per workspace; a "fleet" view is not
this step).

---
## 10. The model loop: ACP-only, with DSH as the evidence (E139/E140)

### 10.1 A2 restated, now with a shipped implementation on the other end

§6.1's A2 ("no first-party model loop in core") is unchanged, and this pass found the strongest
evidence for it yet: **DeepSeek Harness ships an ACP server as a product feature**, so the thing a
"harness layer" would re-implement is a peer we can call.

| DSH fact (verified in the installed 0.2.2-rc.5) | evidence |
| --- | --- |
| `dsh --profile acp` exists and is a **stdio ACP server** | `@deepseek-ai/dsh-acp-app` README: "Automation-only ACP stdio application profile"; `dsh --profile acp --help` writes help and exits without claiming stdin/stdout, so the profile is a first-class launch mode |
| stdout is **protocol-only** (NDJSON JSON-RPC frames) | "Stdout is reserved for newline-delimited ACP JSON-RPC frames"; the bundle disables model-generated session titles because "ACP exposes no title surface" |
| it is **ACP v1** | `dsh-acp` README: "Stable ACP v1 plus `session/list`, `session/resume`, `session/close`, and Streamable HTTP MCP support" |
| it supports multi-session, model/reasoning-effort config options, stdio **and** HTTP MCP declarations, permission prompts, cancellation (`session/cancel` + `$/cancel_request`), persistence across restarts (list/resume/close) | `dsh-acp` README's protocol-contract table |
| it **omits**: `session/load`, deletion, fork, additional directories, SSE/ACP-transport MCP, modes, commands, plans, terminals, client filesystem operations, elicitation | `dsh-acp` README's "Unsupported surfaces are omitted or rejected" sentence |
| it uses a **different SDK generation** than ours (`@agentclientprotocol/sdk 1.4.0` in the devDependencies vs our Rust `5.6.1`) | `@deepseek-ai/dsh/package.json` devDependencies |

That last row is the valuable one: the opt-in real-adapter job against DSH is **cross-implementation
conformance** (a TS SDK at 1.4.0 against a Rust SDK at 5.6.1), not a mirror test. It is the best
available evidence that our client is protocol-correct rather than self-consistent.

### 10.2 What codedon is, in the agent stack

| layer | owner | this step |
| --- | --- | --- |
| model, prompt assembly, tools, compaction, subagents, skills, approvals policy | the **harness** (Claude Code / Codex / opencode / DSH / custom) | never ours (A2) |
| protocol, process lifecycle, transcript, queue, permissions gate, `fs/*` boundary, sandbox tier, evidence | **codedon** | built here |
| orchestration **over** sessions (create child sessions with a worktree, prompt, receipt obligation; report) | codedon, allowed by A2 | designed in §10.4, built after step 10 |

### 10.3 The adapter matrix: capability-driven degradation

Every row is the reason the registry's capability flags exist; the UI must offer exactly what the row
supports and name the fallback.

| adapter (2026-12-02) | licence / version | protocol | load / resume | plans | subagents | client `fs/*` used | terminal/* used | degrade to |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **DSH** `dsh --profile acp` | MIT, 0.2.2-rc.5 | v1 + list/resume/close | resume (no load) | no | reported by the harness internally, **not** as `subagent_update` | no (rejects client fs ops) | no | compose prompts ourselves; no replay from the adapter (resume without replay) |
| **Claude Code** `@zed-industries/claude-code-acp` | Apache-2.0, 0.16.2 (2026-02-17) | v1 | load (measured in the old engine) | yes | adapter-dependent | yes | no (adapter not advertised) | staged `fs/*` gate applies; resume = load |
| **Codex** `@zed-industries/codex-acp` | Apache-2.0, 0.16.0 (2026-06-08) | v1 | adapter-dependent | yes | adapter-dependent | yes | no | same |
| **opencode** `opencode acp` (`opencode-ai` 1.19.6) | MIT, 2026-11-17 | v1 (subcommand detected by `--help`) | adapter-dependent | yes | yes (it has its own subagent feature) | yes | no | same; its own server auth/network failures are surfaced verbatim |
| **custom** `harnesses.json` entry | user's | whatever it speaks | probe only | — | — | — | — | everything unknown is *unknown*, and the UI says so |

Two honesty rules from the old product, kept because they were tested: **a version string is not a
capability** (`--version` output is not an API; a timeout reports `version_timeout` with no version), and
**no flag is invented** for a CLI that does not document it (terminal launch shows the exact argv or says
"launched as-is"). A concrete instance surfaced in this pass: npm's `opencode-ai` latest is **1.19.6**
(2026-11-17) while the old engine's reference machine recorded `opencode v2.2.5` — a different version
*line*, not necessarily a different product. The registry therefore probes the **`acp` subcommand via
`--help`** (as the old engine did) instead of inferring anything from a version number, and the recorded
version is displayed, never interpreted.

### 10.4 Orchestration over sessions (allowed, not built here)

A2 explicitly allows a supervisor that creates child ACP sessions, gives each a worktree, a prompt and a
receipt obligation, and reports. Step 10 builds the **primitives** (session creation, queue, permission
answers, receipts' evidence drafts) and *not* the workflow engine; the first consumer is Phase 2's
`agents_*` orchestration. What must not happen, and the design prevents by omission: a "supervisor" that
calls a model to decide what to do — that would be a first-party loop through the back door. The
supervisor's inputs are user/queue/data facts; its outputs are the same verbs the UI has.

### 10.5 The one narrow exception (unchanged)

If the product needs a model call (e.g. a local summariser for annotations), it is **one narrow service
with its own key handling**, not a loop (§6.1). Nothing in this step needs it; annotations are batched
into a prompt for the *agent* to interpret, which is cheaper and avoids a second intelligence.

---

## 11. Testing: the doubles, the goldens, and the CI shape

### 11.1 `--fake-acp`: a real separate process speaking the real wire (E138)

Two doubles, because they prove different things:

**`codedon-fake-acp`** — built with the SDK's **`Agent` role** (`Agent.v1().connect_to(stdio())`), so it
is protocol-conformant by construction and exercises our client against an independent implementation of
the *same* protocol (not the same crate's client half). Mode matrix (argv or a scripted env file; one
goldens test per mode):

| mode | prompt / trigger | what it proves |
| --- | --- | --- |
| `normal` | `hello` | `agent_message_chunk` streaming, `end_turn` settle, the row model |
| `permission <category> <inside\|outside>` | generated | the 18 matrix cells + remembered kind + option-by-kind selection |
| `fs-read <path>` / `fs-write <path> <text>` | generated | the `fs/*` matrix (outside root, secret, binary, too large, not found) |
| `loadsession` / `noloadsession` | session start | `session/load` success and `409 agent_load_unsupported` with the exact body |
| `resume` / `noresume` | session start | `session/resume`, replay cursor behaviour |
| `plan` / `subagent` / `compact` / `notice` | prompt | the update taxonomy: plan replacement, child capsules, compaction rows, notices |
| `cancel` | `wait` + cancel | `stop_reason:"cancelled"`, pending permissions answered `cancelled`, `$/cancel_request` |
| `precancel` | prompt then immediate cancel | the fake never receives a prompt-then-cancel pair (the pre-cancel guard) |
| `exit <code>` | prompt | the exit latch (`Exited`, code, stderr tail), slot still held, restart gets a new `acp_session_id` |
| `flood <n>` / `big` | prompt | ring eviction (`dropped`, `first_seq`, `gap`) and the 64 KiB two-stage bound golden |
| `stderr-noise` | any | stderr is never parsed as protocol |
| `close-during-turn` | prompt | close answers the in-flight turn's permissions, no panic |
| `config-options` | session start | the model/reasoning-effort selector plumbing (`session/set_config_option`) |
| `chunk-order` | prompt | adjacent text blocks join without a separator; a final tool status is not reverted |

**`codedon-fake-acp-raw`** — a hand-rolled ndjson peer (no SDK) for **wire goldens**: malformed JSON
line, a JSON array (must get exactly one `-32600` with `id:null` and the session must survive), invalid
UTF-8 bytes, a 40 MiB line (engine refuses and kills), a missing trailing newline, CRLF, two frames in one
read, wrong `protocolVersion`, an unknown method, a response with an unknown id (dropped silently). This
is the *deliberately different* implementation — its job is to be wrong in ways the SDK's client might
assume away.

`Channel::duplex()` (the SDK's in-process transport) is used for `codedon-agents`' own unit tests only;
the step-10 gate requires the real process, because the gate is about the transport and the process tree.

### 11.2 MCP doubles

- **In-process**: `tower::ServiceExt::oneshot` against the engine's `/v1/mcp` route — the era matrix
  (legacy `initialize`, modern `server/discover`, `-32022`, `-32602` for missing `_meta`), the tool list
  golden digest, the resource/template tables, and every refusal.
- **Real stdio binary**: `CARGO_BIN_EXE_codedon_mcp` spawned by the test harness over pipes (the
  `engine/tests/support` pattern from step 3), driven by `rmcp`'s **client** half (`client` feature in
  dev-dependencies only) so the wire is exercised by an independent implementation of the protocol.
- **`POST /v1/mcp/verify`** is itself a test: it spawns the real binary and round-trips.

### 11.3 Goldens that must exist before the code is "done"

`initialize` params (the §3.4 capability set), the permission-matrix table (generated from the same data
the test iterates), the 64 KiB event-bound payload bytes, the `fs/*` refusal code table, the queue event
payloads, the MCP `tools/list` digest and the `server/discover` response, and the DSSE PAE bytes (Phase
2). A golden diff is a reviewed change; that is the rule that makes a protocol bump visible.

### 11.4 CI

`cargo test --workspace --locked` on **`windows-2025` and `macos-14`** with no `continue-on-error`; the
fake-driven suites are **not** `#[ignore]`d; the real-adapter job is `#[ignore]`d and runs in **one
opt-in job** that may fail for credentials but must **report the failure verbatim** (the old measured
`Authentication required` / `ECONNREFUSED` behaviour is the model: a real failure is reported, never
faked). `cargo deny`, the DAG gate (with the new `agents`/`mcp` edges), the licence gate and
`THIRD_PARTY.md` regeneration are part of the same job.

---

## 12. The step-10 gate (measurable form)

The architecture's gate (§14 step 10) is the baseline: *the 19-case permission matrix and the queue
state-machine suite pass against the fake adapter over the real API; a fake-driven end-to-end turn
produces `events.jsonl` and a resume that works; one **opt-in** job records a real-adapter transcript
(`opencode acp` or `dsh --profile acp`) and is allowed to fail for credentials — reported, never faked;
MCP `server/discover` negotiates `2026-07-28` and the legacy `initialize` path both pass.* This table
keeps those four requirements and makes each falsifiable. All on Windows 11 and macOS 15+, numbers
recorded under `docs/evidence/step10/`.

| # | gate | threshold / evidence | new/changed |
| --- | --- | --- | --- |
| G10-1 | **Fake adapter is real** | `codedon-fake-acp` is a workspace member binary, spawned by the engine, speaking ACP v1 over stdio; `cargo test --workspace --locked` builds it on both OSes; the prompt matrix of §11.1 runs every mode; **no test in the suite mocks the transport** | as architecture |
| G10-2 | **Handshake and version** | fake asserts the exact `initialize` params (golden: `protocolVersion:1` + the §3.4 capability set + `clientInfo`); a fake answering `2` → `502 agent_protocol_mismatch` with both versions **and the process is gone**; `session/new` with an empty id → `502 agent_session_failed`; unknown-id response is dropped, not a panic | new |
| G10-3 | **Session machine** | start→idle→prompting→idle; `Exited` stays listed and holds its slot (`429 agent_session_limit` on the 5th); restart refuses while active (`409 agent_turn_active`); close answers pending permissions `cancelled` *before* the kill; supervisor reaps a dead adapter with the exit code and stderr tail; a 30-minute turn clock is tested with an injected clock; **no silent restart** | sharpened |
| G10-4 | **19-case permission matrix** | the 18 (category × policy) cells asserted against the fake (allow/deny/prompt + the selected `optionId` **by kind**), plus the remembered-kind case; a permission naming the wrong `sessionId` → `-32602` and no pending entry; an empty `options` list → `cancelled`; every answer writes `agent_permissions` with `policy_sha256`+`nonce`; a missing answerer is `unavailable` (never a grant) | as architecture (sharpened) |
| G10-5 | **`fs/*` gate** | table of (path, content, expected code): `..` escape, absolute-outside, `.git/config`, `.env`/`id_rsa`, binary, >1 MiB, symlink, directory, escaping-parent; the `{"line":1}` precedence quirk is a golden; an atomic write preserves mode; a **negative capability test**: with `fs` not advertised the fake's call gets `-32601`: one code path, two behaviours | new |
| G10-6 | **Queue state machine** | enqueue order, dedupe by `request_id`, cap 50 (`429`), edit-in-flight/sent refusals, remove/restore position, reorder permutation (`400` on a bad set), drain order, failed→halt with the adapter's error, retry backoff (immediate first, 1/2/4…30 s, `409 agent_retry_backoff` with `retry_after_ms`), cancel keeps the queue, **interrupted `sending` settles `failed`**, bounded event payloads, the full 400/404/409/413/429 taxonomy; the suite is driven **over the real API** | as architecture |
| G10-7 | **Event ring + JSONL** | 2 000-event ring with `dropped`/`first_seq`/`gap` semantics; the 64 KiB bound golden (a 100 000-char chunk); `?since=` windowing; `events.jsonl` has one object per line, survives an engine restart, and `persist_error` is reported (not fatal) | new |
| G10-8 | **Fake-driven end-to-end + resume** | one scripted turn (prompt → chunks → tool call → permission → settle) produces `events.jsonl` + the SQLite rows; `session/load` resume keeps turns; `noloadsession` → `409 agent_load_unsupported` with the exact body and the persisted row **byte-unchanged**; `mode:"replay"` → one turn with the preamble, `replay.messages == min(12, recorded)`; a live session refuses resume (`409 agent_session_active`) | as architecture |
| G10-9 | **Registry and detection** | ≥4 registry entries probed on both OSes with a fake installed under a temp `PATH`; 3 s probe timeout; 60 s cache (second probe is a counter no-op); Windows `.cmd` shim resolution and quoting; `acp.json`/env precedence; a malformed file records errors and does not raise; `version_timeout` with no guessed version; **never spawn an adapter before the workspace is trusted** | new |
| G10-10 | **MCP stdio dual-era** | one process serves legacy `initialize` and modern `server/discover`; modern request gets `resultType:"complete"` + `_meta.serverInfo` + `ttlMs`/`cacheScope`; an unknown version → `-32022` with `supported`/`requested`; a modern request missing `_meta` → `-32602`; a JSON array → one `-32600` with `id:null` and the server survives | as architecture |
| G10-11 | **MCP HTTP** | `POST /v1/mcp` with the engine token: modern stateless (no `Mcp-Session-Id`), legacy session mode; no token → 401 before any MCP read; foreign `Origin` → 403; `Mcp-Method`/`Mcp-Name` headers emitted and validated for `2026-07-28`; a 1 MiB line cap and a slow body are refused | new |
| G10-12 | **Tool surface contract** | `tools/list` golden digest (21 tools) + per-tool annotations (`readOnlyHint`/`destructiveHint`); `files_replace` is **dry-run by default** (no write without `apply:true`); unknown tool → `-32602`; a policy-refused mutating tool → a **tool error** the model can read; `resources/list` + `templates/list` counts match the contract (**3/3** at step 10, 3/4 with `receipt://` in Phase 2) | new |
| G10-13 | **Refusals and non-widening** | `resources/subscribe`/`unsubscribe` and `subscriptions/listen` → `-32601` with the reason; `tasks/*` → `-32601` "extension not declared"; an unregistered root → `-32602`; MCP cannot change a session's policy or answer its own permission; `POST /v1/mcp/verify` reports negotiated revision + counts + latency | new |
| G10-14 | **Sandbox tier honesty** | staged session: stage created, `cwd` = stage, `fs/write` lands in the stage and the real root is untouched, `diff` shows it, `apply` writes the root, `discard` deletes, idle reap **discards**, `apply` during a turn → `409 agent_turn_active`; every session's `tier`/`backend`/`capabilities`/`limitations` equals the probe's rows; `outside_write_os` and `network` are `record` (or `deny` where measured) and the UI string is generated from them | as architecture (sharpened) |
| G10-15 | **Opt-in real adapter** | one `#[ignore]`d job runs `opencode acp` **and** `dsh --profile acp`: create session, prompt, consume updates, close; **failure for credentials/network is reported verbatim** (the old records' `Authentication required`, `ECONNREFUSED`); the job records the transcript path and the negotiated `protocolVersion`; it never asserts a reply | as architecture |
| G10-16 | **Determinism and hygiene** | the fake suite 20 consecutive runs, zero flakes; `cargo deny` + DAG + THIRD_PARTY green; no shell string anywhere in the adapter spawn (grep + argv-type test); the engine token appears in no session file; audit records exist for session/permission/fs-write/adapter-install; `windows-2025` and `macos-14` required, no `continue-on-error` | new |

**What this gate deliberately does not prove:** that a particular harness behaves (the opt-in job
reports); that the sandbox denies network (the tier says it does not, at step 10); macOS `sandbox-exec`
behaviour (probe + §18); real model quality/cost; the receipt verdicts (Phase 2); the UI's rendering
(step 6's harness, extended in §9.9).

---

## 13. Risks (each with a falsifier)

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R10-1 | **SDK churn breaks the client** (`agent-client-protocol` releases weekly; a minor bump changes the v1 API) | high | medium | exact pin + recorded upgrade + protocol goldens + `cargo deny`; the SDK's version-typed connection confines a v2 change to a module import | a bump that changes a golden without a reviewed diff, or a patch release that fails G10-1 |
| R10-2 | **The 19-case matrix passes against a fake and the real adapters disagree** (each harness's `toolCall.kind` vocabulary differs) | medium | high | the matrix is about categories; the mapping from `kind` is a tested function with an `other` fallback; the opt-in job records real kinds | a real adapter kind that maps to `read` while it writes |
| R10-3 | **Windows tree-kill fails for an adapter that escapes the Job Object** (an elevated child, or a detached process) | low | high | the Job Object is created before spawn and kill-on-close is asserted; `Exited`/`close` are tested with a grandchild; the limitation is recorded per session | a grandchild alive after close (asserted by pid in CI) |
| R10-4 | **The queue double-delivers** because a failed `session/prompt` is retried although the adapter inserted it | medium | high (duplicate turns) | v1 has no idempotency key: a `sending` row is settled `failed` with "retry it" and **never** auto-retried; the retry route is explicit and the UI says "may have run"; the falsifier is a receipt/transcript showing one prompt text with two turns | a retry that produces two turns for one submitted prompt |
| R10-5 | **The transcript lies after a gap** (SSE/ring gap stitched silently) | medium | high | `gap`/`dropped` are first-class; the panel resets and re-reads; the JSONL is the durable copy and the UI says when the replay is partial | a UI transcript that does not match `events.jsonl` |
| R10-6 | **The MCP tool surface drifts** (a tool renamed/removed silently breaks agents) | medium | medium | digest golden, `instructions` version, CHANGELOG rule, additive-only policy; refusal codes are tested | a tool removed without a version bump |
| R10-7 | **A sandbox claim outlives its measurement** (a macOS update removes `sandbox-exec`; a job object fails to apply) | medium | critical (false safety) | tier derived from the probe, recomputed per session, cached 10 min; a failed probe downgrades the tier; the badge is never configured | a session labelled `t3` whose `outside_write_os`/`network` probe row says `record`/`allow` |
| R10-8 | **CI runs one OS** (the macOS gap that haunted the old repo) | low | high | both-OS matrix, no `continue-on-error`, the macOS-specific unknowns in §18 | a macOS-only failure in the fake or queue suites |
| R10-9 | **Accepting the SDK imports a large dependency tree** (`process` pulls `async-process`, `rustix`, `windows-sys`, …) | medium | low/medium | measured once at step 10 (`cargo tree` + binary size) and recorded; `stdio` + `process` only, never `unstable_*` or `wasm_js` | a `cargo tree` growth not recorded in THIRD_PARTY.md |
| R10-10 | **The queue state diverges from the UI's projection** (two writers) | medium | medium | engine rows are the only durable state; the panel applies full row lists from events; a reload test asserts identity | a panel reload that changes the queue's order or states |
| R10-11 | **Receipt evidence is over-claimed** (an agent turn treated as verification) | medium | critical (the product's honesty) | turn evidence is T4 by construction; the verdict engine's independence floor + rule 5; the Phase-2 grep guard (`prose_used_as_evidence == false`) | a receipt whose only positive evidence is `role:"agent"` and whose state is not `partial`/`unverified` |
| R10-12 | **The AppContainer deferral becomes permanent** (the tier table's `t3` never lands) | medium | medium | the tier row exists in the contract with `available:false` + the reason; step 12's helper is scoped in `codedon-platform`; the old measured probe is the acceptance test | a release that claims network denial without a `t3` probe row |

---

## 14. What changed since the architecture and the step-9 record (E118–E140)

**E118 — ACP now has an official Rust SDK, and it is the client.** `agent-client-protocol 5.6.1`
(Apache-2.0, MSRV 1.88, edition 2024, published 2026-11-25, ~2.84 M recent downloads) ships
Client/Agent/Proxy/Conductor roles, typed handlers, high-level session APIs, an in-process `Channel`
transport, and `AcpAgent` — a stdio child transport with NDJSON framing, malformed-frame preservation, a
1 s graceful close then `SIGTERM`/`SIGKILL` on the process group. The old engine's hand-rolled line client
(`rust-acp-plan.md` §1.1, ~1.5 kLOC of reader/pending-map/dispatch) is now a liability: it cannot track
v1's optional surface without re-deriving the schema. Adopt the SDK; keep the hand-rolled peer only as
`--fake-acp-raw`.

**E119 — ACP is two protocols; v1 is the one with peers.** v1 stable (types in
`agent-client-protocol-schema 1.22.0`) and v2 Preview since 2026-11-20 (JSON Schema `2.0.0-beta.1`,
"not frozen", minor releases may change the API). Every shipping
adapter predates v2: `claude-code-acp 0.16.2` (2026-02-17), `codex-acp 0.16.0` (2026-06-08). Speak v1;
take v2 when a peer ships it (a module import, not an architecture change).

**E120 — The advertised client capability set is now a contract, and it should be small.**
`auth.terminal`, `fs.readTextFile`/`writeTextFile`, `terminal`, `elicitation`, `plan`, config options,
`session.compaction`, `session.notices`, `subagents` — omitted means unsupported. Step 10 advertises fs
read/write + plan + subagents + compaction + notices + boolean config options, and **not** terminal,
elicitation or `auth.terminal`; a fake that calls an unadvertised method gets `-32601` and the session
survives.

**E121 — Subagents, plans, compaction and notices are wire facts.** `subagent_update`/`session_message`
are stable in v1 (the `unstable_subagents` feature was removed), `plan`/`plan_removed` are stable in both
versions, and compaction/notices are capability-gated updates. §6.8's A4 ("show child activity only when
reported") is now implementable without inference — a child capsule exists exactly when the adapter
announces one.

**E122 — Cancellation is four mechanisms, not one.** `session/cancel` (with the required `idle` +
`stopReason:"cancelled"` ordering), `$/cancel_request` for held prompts/permissions/elicitations,
`-32800` for prompts dropped before insertion, and the SDK's `Responder::cancellation`. The old
pre-cancel flag check (cancel before the prompt is written → settle without contacting the agent) is
still required and is now testable through the fake's `precancel` mode.

**E123 — v1 has no idempotency key; v2 does.** v2's `send_prompt_blocks_with_key` / `idempotencyKey`
would let a prompt be retried safely; v1 does not, so the queue's `request_id` is the only dedupe and a
failed delivery must be retried by a human (E134). Recorded so a future v2 move is a known win.

**E124 — Resume has three honest modes.** v1 offers `session/load` (loadSession capability) *and*
`session/resume` (with optional replay); the old engine had load + replay. DSH supports resume but
**not** load; claude-code-acp advertises load. The contract now names `load | resume | replay`, and a
failed load must not clobber the persisted transcript.

**E125 — The SDK kills the process, not the tree, on Windows.** `AcpAgent`'s documented shutdown is
process-group `SIGTERM`/`SIGKILL` on Unix and "the process is killed" on Windows; npm `.cmd` shims spawn
grandchildren (`cmd.exe /c node …`). Step 10 therefore keeps `win32job` (created before spawn,
kill-on-close) — the SDK does not replace step 8's tree-kill decision, it narrows where it applies.

**E126 — `rmcp 3.12.0` deletes the hand-rolled dual-era MCP server.** It implements `2026-07-28` *and*
`2025-11-25`+, `server/discover` + legacy `initialize`, `-32022`, `resultType:"complete"`,
`ttlMs`/`cacheScope` caching, `Mcp-Method`/`Mcp-Name`/`Mcp-Param-*`, MRTR, the tasks extension and
stateless Streamable HTTP — the exact matrix `mcp-server.md` built twice (Python and `fmtmcp`). Keep the
*decisions* (one implementation, two transports, refusals with reasons, tool versioning), delete the
implementation.

**E127 — The tasks refusal flips.** The old server refused `tasks/get|update|cancel` because nothing
implemented them. `rmcp` implements the `io.modelcontextprotocol/tasks` extension, so step 10's refusal is
"this server does not declare the extension" (spec-correct and honest) and the first long-running tool
adopts `TaskManager`. `resources/subscribe`/`subscriptions/listen` stay refused with a reason because the
engine's event bus is workspace-level, not resource-level.

**E128 — MCP auth for a loopback server is the engine's token, not OAuth.** `rmcp`'s `auth` feature
(OAuth 2.1, `oauth2`, `reqwest`) is for remote servers; codedon's HTTP MCP mount reuses the step-3
bearer-token + Host/Origin middleware. A token file at 0600 is the control; OAuth to yourself is a
dependency.

**E129 — The MCP tool surface is a contract, not a list.** 21 namespaced tools with MCP annotations, a
golden digest, an `instructions` version, additive-only policy, and per-tool caps. `receipt_*` and
`computer_*` are *not listed* until the build can honour them — the old server's one rule that matters
most.

**E130 — `unsafe_code = "forbid"` decides the sandbox architecture.** `forbid` cannot be overridden, so
AppContainer/ACL/FFI code cannot be a workspace crate. Step 10 ships `t2` (staged + Job Objects + `fs/*`,
network open); AppContainer is an out-of-workspace helper — the old repo's `tools/sandbox-spawn` shape —
or `codedon-platform`'s documented opt-out at step 12. The tier table in the contract names `t3`/`t4` as
`available:false` with reasons.

**E131 — Linux sandbox crates are irrelevant.** `deny.toml`'s targets are Windows x64 + macOS arm64;
`landlock 0.4.8` (MIT/Apache-2.0, maintained) would never run in a shipped build, and `birdcage 0.8.1` is
GPL-3.0-or-later (forbidden) and Linux-first anyway. The two-platform target list is the first filter,
and it is cheap to apply.

**E132 — macOS has no cheap kernel jail; measure, don't claim.** `sandbox-exec` is deprecated but present
and can express `(deny network*)` + write-only-the-stage; App Sandbox entitlements do not fit a
user-folder IDE. Step 10 probes `sandbox-exec` + a generated SBPL profile at startup and only labels `t3`
when the probe passes. `[UNVERIFIED on macOS 26]`

**E133 — opencode-rune's queue is two machines, Rust but Rune-bound.** `features/inbox` depends on
`rune`, `opencode-ui`, `opencode-kit/kernel/platform/storage/runtime`; the portable asset is the machine's
states/operations/effects/timeouts (`Idle|Editing|Mutating|EditingWhileMutating`;
`Steer|Remove|Undo|Requeue|Delete|Edit|Reorder|First`; 60 s mutation, 30 s gone, 60 s undo-doubt). Adapt
with the MIT header and commit `301cf1b`, never vendor or path-depend.

**E134 — The queue is ours because v1 has no inbox.** ACP v1 is one prompt per turn and leaves a second
prompt to the agent; the queue therefore lives in the engine, is keyed by session, and its `request_id` is
the only idempotency that exists. This is also why a failed delivery is retried by a human, not a loop.

**E135 — Receipts: export the standards, own the format.** No standard has the four-valued verdict with
coverage/defeaters; `in-toto 0.4.0` is stale (2024-12) and DSSE PAE is ~20 lines, so the statement/envelope
are first-party with byte goldens. Signing ships as `minisign` (the updater's key family, offline, signs
stored bytes); Sigstore/cosign is deferred with a named trigger (a third-party verifier who does not trust
the user's key). Never emit a VSA `PASSED` unless the verdict is `verified`.

**E136 — Approvals are the only causal record the engine owns.** ACP turns are adapter-reported (T4/T5);
the permission bridge is engine-owned, so `provenance.approvals[]` with `policy_sha256` + `nonce` is the
one place a receipt can say what was approved, by whom, under which policy. That binds approvals to action
parameters instead of prose (§6.4) and makes "denied, yet it happened" reachable as `unassessable`.

**E137 — The agent UI is unchanged technology and changed information.** Step 6's React 19.3.1 + React
Aria 1.22.1 + TanStack Virtual 3.14.31 stand; the panel is a view-model problem: a closed row-kind set, a
`sessionUpdate`→row mapping with a table test per variant, seq dedupe with gap resets, tool cards by
`toolCallId`, permission cards with keyboard isolation, a queue strip over engine rows, child capsules,
compaction/notice rows. No new dependency.

**E138 — The fake adapter should be built with the SDK's *Agent* role, plus a deliberately broken
peer.** An SDK-agent fake is conformant by construction and independent of our client half; a hand-rolled
`--fake-acp-raw` peer is where malformed frames, arrays, wrong versions and oversize lines are tested. The
in-process `Channel` is for unit tests only; the gate requires a real process.

**E139 — DSH is a first-class ACP v1 peer, and a conformance gift.** `dsh --profile acp` (0.2.2-rc.5) is
an ACP v1 stdio server: stdout is protocol-only, multi-session, model/reasoning-effort config options,
stdio+HTTP MCP declarations, permission prompts, cancellation, persistence with list/resume/close — and
it deliberately omits `session/load`, fork, terminals, client fs ops, plans, commands, modes and
elicitation. It pins `@agentclientprotocol/sdk 1.4.0` (TS) while we use Rust 5.6.1, so testing against it
is cross-implementation conformance.

**E140 — No first-party model loop, and the exception is narrow.** A2 stands; DSH's existence as an ACP
peer is the evidence. Orchestration over sessions is allowed and is built after step 10; the one allowed
model call remains a narrow service with its own key handling.

---

## 15. Proposed edits to the governing documents (proposed, **not applied**)

1. **§6.1 (table + A1)**: change the "ACP harness" row's mechanism from "`agent-client-protocol`-shaped
   JSON-RPC over stdio, spawned by the engine" to "**ACP v1 via the official `agent-client-protocol`
   Rust SDK** (`Client.v1()` + `AcpAgent`)"; add a sentence that **v2 is Preview and not spoken**, with
   the trigger (an adapter shipping v2). Add the Windows tree-kill caveat (E125).
2. **§6.1 A2**: add the DSH-ACP evidence sentence and the "cross-implementation conformance" status
   (E139/E140).
3. **§6.2**: state the three resume modes (`load | resume | replay`) instead of two (E124); add the tier
   field to the `AgentSession` shape and the `agent_sessions`/`agent_turns`/`agent_queue`/
   `agent_permissions`/`agent_annotations`/`agent_adapters` tables (E130).
4. **§6.4**: replace "On Windows the AppContainer helper (`rappct`/`win32job`/`windows`) is the intended
   backend" with the **tier table (t0–t4)** and the `unsafe_code = "forbid"` reason AppContainer cannot be
   a workspace crate; name `codedon-platform`/the out-of-workspace helper as the `t3` artifact (E130).
5. **§6.7 (A7)**: replace the hand-rolled dual-era description with "**`rmcp 3.12** serves both eras from
   one server**", keep the era matrix as the *acceptance test* rather than the implementation, change the
   ~25 tool list to the 21-tool table, and record the tasks decision (E126/E127) and the auth decision
   (E128).
6. **§6.5/§6.8 A4**: add `subagent_update`/`session_message` as the wire source for `ChildActivity`
   (E121).
7. **§3.3 crate table**: add the two halves of `codedon-agents`, `codedon-mcp`'s thin-client rule, and
   `codedon-receipt`'s Phase-2 note; add the `agent-client-protocol`/`rmcp` pins to §12.1 with their
   licence rows (`Apache-2.0`, already allowed) and to `THIRD_PARTY.md`.
8. **§8.2**: add the six `agent_*` tables + the migration/`user_version` bump; state that the queue is its
   own table (the §6.3 promise made concrete).
9. **§14 step 10 gate**: replace with G10-1…G10-16 (§12), and add the step's own dependency note ("step 9
   must land `codedon-terminal` first; the `terminal_*` tools are this step's").
10. **Contract**: revision 6 (or 7) adds the `/v1/agents/*` routes of §5.4 + sessions/harnesses/probe/
    diff-apply, the `/v1/mcp` mount and `/v1/mcp/verify`, the new closed `EventType`s (`agent.turn`,
    `agent.permission`, `agent.queue_updated`, `agent.queue_sent`, `agent.queue_failed`,
    `agent.harness_changed`, `agent.sandbox`), the new `ErrorCode`s (`agent_*`), the `AgentSession`/
    `QueueItem`/`Harness`/`SandboxTier` wire types, and the MCP tool-list digest.
11. **§15 risks**: adopt R10-1…R10-12.
12. **§16 open questions**: the v1 schema's exact `session/resume` capability field and cursor shape (§18
    item 1); `sandbox-exec` on macOS 26 (§18 item 4).

---

## 16. Work hand-off (write scopes, so the step can be parallelised)

| task | scope (write) | work | gate |
| --- | --- | --- | --- |
| **T10-1 model + contract** | `crates/model/src/{agent.rs,event.rs}`, `crates/api/src/{agents,mcp}.rs`, `contract/v1/**` | `AgentSession`/`Policy`/`QueueItem`/`Harness`/`SandboxTier` vocabulary; the new closed events and error codes; the route table; contract revision + goldens + CHANGELOG | G10-2, G10-12 |
| **T10-2 agents pure half** | `crates/agents/src/{policy,session,queue/machine,queue/plan,capabilities}.rs` (+ tests) | the 19-case matrix, option selection, the delivery machine, caps/backoff, resume-mode decision; **no IO** | G10-4, G10-6 |
| **T10-3 agents IO half** | `crates/agents/src/{rpc,spawn,registry,fs_gate,ring,jsonl,adapter*,install}.rs` | SDK wiring, Job Object spawn, supervisor, fs gate, ring + JSONL, detection/install | G10-2/3/5/7/9/16 |
| **T10-4 fake adapter** | `crates/agents/src/bin/codedon-fake-acp*.rs`, `crates/agents/tests/fake/**` | both doubles, the mode matrix, the goldens | G10-1, G10-2 |
| **T10-5 engine routes** | `crates/engine/src/{agents,mcp,router}.rs`, `crates/engine/tests/{agents,mcp}.rs`, storage migration | the routes, the persistence wiring, the SSE events, the supervisor task | G10-3/6/8/10/11 |
| **T10-6 MCP server** | `crates/mcp/**`, `Cargo.toml` | rmcp server, 21 tools, 5+4 resources, refusals, stdio bin, HTTP mount, verify | G10-10…G10-13 |
| **T10-7 sandbox tier** | `crates/agents/src/sandbox*.rs`, stage integration | staged create/diff/apply/discard, job limits, probe, tier derivation, macOS `sandbox-exec` probe | G10-14 |
| **T10-8 receipts evidence** | `crates/agents/src/evidence.rs`, `crates/storage` evidence tables, (Phase 2) `crates/receipt/**` | the turn/permission/terminal evidence records + the draft; receipt crate only if the budget allows | §8.6 |
| **T10-9 UI panel** | `apps/codedon/src/lib/agent/**`, `src/components/agent/**`, `package.json` | the rail, transcript, tool cards, permission cards, queue strip, child capsules, annotations; Vitest + Playwright + aria snapshot | §9.9 |
| **T10-10 evidence + docs** | `docs/scaffold-step10-evidence.md`, `docs/DECISIONS.md`, `THIRD_PARTY.md`, `deny.toml`, `.github/workflows/ci.yml` | two-OS matrix, the opt-in real-adapter job, every gate number + command, `docs/terminald.md`-style appendix for the MCP surface | G10-15/16 |

**Hand-off notes the next step must not rediscover:**

- **`codedon-mcp` never re-implements engine logic**; a tool that needs a new capability adds a `/v1`
  route, and the stdio binary follows.
- **The MCP tool list digest and `instructions` version are the contract**: a tool change is a reviewed
  diff in `contract/`, the same discipline as a schema revision.
- **The `tier` is derived from the probe, never configured**; if step 12 adds AppContainer, it changes the
  probe's `available` rows plus the emit path, not the contract.
- **The queue is the only place a prompt can wait**, so the "send notes to agent" annotation batch and a
  future orchestration prompt both go through it (delivery states + receipt for free).
- **`--fake-acp` is a workspace member** so `cargo test --workspace --locked` and `cargo deny` cover it;
  it is never spawned by the product.
- **The opt-in real-adapter job may fail for credentials and must say so** — the old records' behaviour
  is the specification.

---

## 17. Sources

Local (read-only references):

- `codedon/docs/rebuild-core-architecture.md` §0, §2.3, §2.6, §3.1–§3.4, §6, §7.2–§7.5, §8.2/§8.5/§8.6,
  §9.5, §10, §12/§12.1/§12.3, §14, §15; `docs/research/step-6-ui-stack.md`, `step-7-editor-stack.md`,
  `step-8-index-lsp-dap.md`, `step-9-terminal-stack.md`; `crates/README.md`, `crates/model/src/event.rs`,
  `Cargo.toml`, `deny.toml`, `contract/v1/{VERSION,CHANGELOG.md}`.
- `_research/codedon/docs/`: `rust-acp-plan.md` §1 (wire contract, state machine, pre-cancel, ring, matrix,
  `fs/*`, meta, resume, detection, fake adapter), `rust-engine.md` (the 44 integration tests, measured
  adapter behaviour), `sandbox.md` (staged copies, backends, the measured probe, AppContainer
  limitations), `mcp-server.md` (the dual-era matrix and every refusal), `agents.md` (terminal layer,
  detection, MCP wiring, review loop, honest gaps), `receipt-design.md` (receipt/1 and the nine verdict
  rules), `receipt-standards.md`/`receipt-implementations.md` (in-toto/DSSE/Sigstore/SVR/SPDX/OTel
  survey), `opencode-rune-generalization.md`, `gpui.md` §The Agent panel, `competitor-dsh.md`.
- `scraplibrary/docs/`: `agents.md` (the newer queue contract), `opencode-rune-generalization.md`,
  `receipt-design.md`, `terminald.md` (the four `terminal_*` verbs).

External (fetched 2026-12-02):

- ACP official Rust SDK: <https://github.com/agentclientprotocol/rust-sdk> — `README.md`,
  `md/protocol-v2.md`, `md/transport-architecture.md`,
  `src/agent-client-protocol/examples/yolo_one_shot_client.rs`; crates.io `agent-client-protocol 5.6.1`
  and `agent-client-protocol-schema 1.22.0` metadata.
- ACP specification: <https://agentclientprotocol.com> — `docs/protocol/v1/overview.mdx`,
  `docs/protocol/v1/initialization.mdx` (raw at
  <https://github.com/agentclientprotocol/agent-client-protocol>), "ACP v2 is available in Preview"
  (2026-11-20), `protocol/v2/migration`.
- MCP: <https://github.com/modelcontextprotocol/rust-sdk> `README.md` (2026-07-28 compatibility, discover
  lifecycle, caching, `Mcp-*` headers, tasks, stateless HTTP, OAuth, deprecations), crates.io `rmcp
  3.12.0`; spec pages `modelcontextprotocol.io/specification/2026-07-28/{basic/transports,basic/versioning,server/tools,server/utilities/caching}`.
- DSH (installed 0.2.2-rc.5): `@deepseek-ai/dsh/package.json`, `@deepseek-ai/dsh-acp/README.md`,
  `@deepseek-ai/dsh-acp-app/README.md`.
- adapters: npm registry `@zed-industries/claude-code-acp` (0.16.2), `@zed-industries/codex-acp`
  (0.16.0), `opencode-ai` (1.19.6), `@agentclientprotocol/sdk` (2.12.0).
- UI: step-6 record's pins verified again on npm (`react-aria-components 1.22.1`,
  `@tanstack/react-virtual 3.14.31`).
- queue prior art: <https://github.com/anomalyco/opencode-rune> — MIT, commit
  `301cf1be94f117ee1aa7b76e487b8196c6085696` (2026-12-01), `features/inbox/Cargo.toml`,
  `features/inbox/src/queue/{machine,mod,edit,restore,run,view,drag}.rs`,
  `features/inbox/src/send_failed/*`.
- crates: `win32job 2.1.0`, `rustix 1.1.6`, `windows 0.101.0`, `rappct 0.13.3`, `landlock 0.4.8`,
  `birdcage 0.8.1`, `minisign 0.10.0`, `minisign-verify 0.3.0`, `ed25519-dalek 3.0.0`, `ssh-key 0.6.7`,
  `sigstore 0.15.1`, `in-toto 0.4.0`, `dsse 0.1.7`, `schemars 1.2.3`, `jsonschema 0.64.1`
  (crates.io `/api/v1/crates/<name>`, licence/MSRV/date/features read from the API).

---

## 18. Unverified and open items (each names the step that discharges it)

1. **The v1 schema's exact resumption surface.** `session/resume` exists (DSH implements it, the SDK has
   `resume_session*` helpers) but the *capability field* an agent advertises and the exact cursor shape
   are not pinned in this record; the docs overview page lags the schema. **Discharge at T10-1/T10-3** by
   reading `agent-client-protocol-schema 1.22.0`'s `v1::schema` and DSH's `initialize` response.
2. **The permission matrix against real adapters.** The 18 cells are the old engine's tested matrix, but
   each harness's `toolCall.kind` vocabulary is its own; the `other` fallback is a judgement.
   **Discharge at G10-15** by recording the real kinds from the opt-in job.
3. **`AcpAgent`'s Windows shutdown.** The docs say "the process is killed"; whether that is
   `TerminateProcess` on the child only (grandchildren survive) is not stated. **Discharge at G10-3** by a
   fake that spawns a grandchild and closing the session (assert by pid).
4. **`sandbox-exec` on macOS 26.** Deprecated since 10.15 and still present in macOS 15; whether it still
   exists and applies SBPL in the target OS is unverified. **Discharge at G10-14** with the startup probe.
5. **The exact Node/Electron behaviour of the adapters' own grandchildren** (claude-code-acp's
   `claude-agent-sdk` child, opencode's server) under a Job Object: the old repo measured the *AppContainer*
   case failing at `session/new`; the Job-Object case is fine but the grandchild count/limits are not
   measured. **Discharge at G10-15** by reading the job's process list during a real turn.
6. **MCP `tasks` adoption.** Whether any step-10 tool should be a task is a judgement (none blocks past
   its timeout); the first candidate is a Phase-2 verify pipeline. **Discharge at Phase 2.**
7. **MCP resource subscription.** Whether the event bus can be projected to per-resource
   `subscriptions/listen` is unverified (it is workspace-level today). **Discharge when a client asks**
   (the refusal is explicit until then).
8. **`rmcp`'s dual-era behaviour with a *legacy* HTTP client that expects `Mcp-Session-Id`** — the
   library documents `legacy_session_mode`; the actual handshake with a 2025-era client is not tested
   here. **Discharge at G10-11** with an older client (or `rmcp`'s own client pinned to a legacy version).
9. **Receipt signing UX.** Whether minisign keys should be generated by the app or discovered (the
   updater already has a public key); key management, trust display and rotation are Phase-2 design.
   **Discharge at Phase 2.**
10. **The DSH ACP profile against this client.** DSH 0.2.2-rc.5 is installed and documented, but the
    real turn is not run here (no credentials in this session). **Discharge at G10-15.**
11. **`windows 0.101.0` feature compile cost** for the future helper (six namespaces) — not measured.
    **Discharge at step 12** with a `cargo build --timings` run.
12. **The measured cost of the SDK dependency tree** (`process` → `async-process`/`rustix`/`windows-sys`)
    on the engine binary — not measured. **Discharge at T10-3** with `cargo tree` + binary size, recorded
    in the step-10 evidence.

---

*End of record. This document proposes; it does not apply. Every pin above is a decision input for
scaffold step 10, and every gate above is fail-closed against the fake adapter before the opt-in real
adapter is allowed to report.*

