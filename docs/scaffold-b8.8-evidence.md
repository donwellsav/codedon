# Scaffold phase B8.8 evidence — the agent terminal workflow + ACP completion

*Evidence record for B8.8 (`docs/PARITY-GAPS.md` §8). Governing documents:
[`docs/PARITY-GAPS.md`](PARITY-GAPS.md) row 28/29 and the B8.8 package row,
[`docs/rebuild-core-architecture.md`](rebuild-core-architecture.md) §14 step 10, and the old
product's [`docs/agents.md`](../../_research/codedon/docs/agents.md) (read-only reference at
`_research/codedon/docs/agents.md`: presets, MCP matrix, review loop, resume matrix).
Commands below were run on this Windows 11 host with Rust 1.99.0 on 2026-12-03, against the
uncommitted integrated tree that also carries B8.7 (revision 17).*

**Claim status legend.** `[VERIFIED]` = a command produced it. `[MEASURED]` = a number from this
machine with its command. `[NOT RUN]` = the gate exists but was not executed here; the missing piece
is named. Nothing is described as measured that was not run.

**Delivery scope.** B8.8 lands the *terminal-agent workflow layer* the old desktop had around a
terminal-launched agent, plus the ACP completion the new engine still lacked: the preset catalogue,
the MCP wiring snapshot and project config writer, the review snapshot and per-hunk accept/revert
(one parser/ids with `/v1/git/hunks`), the pinned adapter install matrix, persisted history and
protocol resume, the receipt-bridge draft, and the UI half: the Agents panel's **Chat / Review /
Changes** tabs, the MCP trust dialog, hunk decisions, history/resume/replay, adapter install, the
receipt bridge, and the terminal's **AGENTS strip + preset launcher + toast + receipt draft**.

It does **not** re-do the ACP session machine (step 10), the terminal daemon (B8.2), the Git routes
(B8.1) or the shell (B8.3–B8.6). It composes them.

---

## 1. What landed (engine)

Contract **schema_revision 18**, digest `fnv1a128:5461e3480c3f57e7cbc20f91aa4e2e30`, **217 route
templates** (B8.7's 205 + 12 B8.8), 466 golden cases (the new request/response types are route-tested
over the wire, not fixture-pinned — the revision-17 projects precedent, recorded as a gap in §9).

| route | behaviour |
| --- | --- |
| `GET /v1/agents/presets` | the eight documented interactive CLIs (Claude Code, Codex, opencode, Gemini, aider, Cursor Agent, omp, custom) with program, default argv, MCP rule, documented resume argv and one bounded `<cli> --version` detection row. Data only: the engine **never launches a preset**. A missing CLI stays listed with `detected:false`. |
| `GET /v1/agents/mcp` | the engine's own stdio server command (`codedon-mcp`, resolved by the one MCP resolution rule) with `CODEDON_ENGINE_URL` + the token **file** path (never the token), plus the documented snippets: project JSON (`mcpServers`), opencode JSON, Codex TOML, generic JSON. Global rows are `written:false`. |
| `POST /v1/agents/config` | project scope only. Merges the `codedon` entry beside existing servers, preserves unknown top-level keys, atomic temp+rename write inside the trusted root, `.bak-<UTC stamp>` of the previous bytes on overwrite, `.git`/`.hg`/`.svn` and credential-shaped targets refused, unparseable existing JSON refused (never clobbered), 128 KiB cap, `agent.config` audit. Global-only (Codex) / no-client (aider) / `scope:"global"` return the snippet with `written:false`. |
| `GET /v1/agents/review` | Git snapshot: branch, total/staged/unstaged counts, insertions/deletions, up to 200 rows with the ACP attribution heuristic (confirmed/likely + source) and the fixed "hint, not proof" note; `cargo check` hint when `Cargo.toml` exists. |
| `GET /v1/agents/review/hunks` | the **same parser, hunk-id formula and attribution fields** as `/v1/git/hunks` (delegates to the B8.1 handler; `codedon_api::git` types). |
| `POST /v1/agents/review/hunks` | review vocabulary: `stage` = accept, `discard` = revert; `unstage` is refused as a review action before any git process starts. |
| `GET /v1/agents/adapters` | the two pinned npm adapters (`@zed-industries/claude-code-acp@0.16.2`, `@zed-industries/codex-acp@0.16.0`), `<workspace>/tools/acp` install dir, npm availability, honest per-row installed/path/version. |
| `POST /v1/agents/adapters/install` | exactly `npm install --prefix <dir> --no-audit --no-fund --save-exact <pin>` behind `CODEDON_NPM`, 120 s bound, bounded output tail, `agent.adapter.install` audit, detection cache invalidated. Refusals: unknown pin `agent_unknown_adapter`, missing npm `agent_npm_missing`, non-zero exit `agent_install_failed` (with tail), already installed `agent_adapter_ready`. **Synchronous, not a durable job** (§9). |
| `GET /v1/agents/history` | the bounded persisted history sidecar (`<data>/agents/history.json`, newest 200, written by the observer from every session snapshot) merged with live sessions; live/resumable flags. Survives an engine restart. |
| `GET /v1/agents/sessions/{id}/history` | the persisted `events.jsonl` rows (bounded, newest kept, `truncated`), live flag; unknown session = `agent_session_not_found`. |
| `POST /v1/agents/sessions/{id}/resume` | rebuilds the start request from the history row and starts a **fresh** engine session with `session/load`/`session/resume`. Live session = `agent_session_active`; `replay` = the documented `agent_load_unsupported` (prompt texts are never persisted — the engine stored digests only since step 10). |
| `POST /v1/agents/receipt-draft` | command, cwd, exit code and the SHA-256 of the captured output as `status:"draft"`, `verified:false` (1 MiB capture cap, `output_truncated` reported). |

New crate code: `crates/agents/src/workflow.rs` (pure: preset table, snippet renderers, config merge,
launch/resume argv, policy flags, adapter pins/argv, receipt draft; **20 unit tests**),
`crates/agents/src/bin/codedon-fake-npm.rs` (the install-route test double that writes the npm
layout and records argv; never the network), `crates/engine/src/http/agents_workflow.rs` (12
handlers), `crates/engine/src/agents.rs` (bounded history sidecar + `read_history`/
`read_history_events`), `crates/api/src/agents_workflow.rs` (26 wire types).

## 2. What landed (UI)

| surface | state |
| --- | --- |
| Agents panel tabs | **Chat / Review / Changes** (the old panel's two extra tabs, Receipts and MCP server, are folded into Changes as collapsible sections; their content and tests are unchanged). |
| Chat | the step-10 transcript, permission cards, queue/outbox and composer, unchanged. |
| Review | the reference snapshot line (`N changed · S staged · +A / -D · branch`), attribution labels (a row without a link says **manual edit**), hunk disclosure per side with **Accept hunk** (`stage`) and **Revert hunk** (`discard`), and the resulting audit sentence. Keyboard/a11y: the tab strip is React Aria `Tabs`; axe wcag2a/aa = 0 in both browsers. |
| Changes | terminal preset rows (detected/version or the missing reason, launch line, documented resume line), **MCP wiring** rows with a **trust dialog** naming the exact file and "the agent already has full local privileges" (write / snippet-only / unsupported states), **history** with Resume (`session/load`), Replay (the engine's honest refusal when it cannot rebuild prompts) and persisted transcript rows, **adapter** rows with Install (disabled with the reason when ready/npm missing) and the install argv/exit/tail result, and the **receipt bridge** draft with its SHA-256 and "not a receipt" note. |
| Terminal dock | the launcher's Agents/resume rows now come from `agent_presets` (interactive CLI + documented `--resume`/`resume`/`--continue`; `argvLine` shell-quotes paths with spaces), an **AGENTS strip** (dot + status word + attention inbox button) sits under the tab strip, a deduped live-region notice + OS notification is raised once per tab/status when an agent/app tab needs attention or finishes while unfocused, and **Collect receipt…** on an exited agent tab produces a `draft` modal via `/v1/agents/receipt-draft` over the captured mirror. The dock still owns no process (B8.2's rule). |
| Commands/bindings | 12 Tauri commands (`agent_presets`, `agent_mcp_wiring`, `agent_config_write`, `agent_review`, `agent_review_hunks`, `agent_review_hunk_decision`, `agent_adapters`, `agent_adapter_install`, `agent_history`, `agent_session_history`, `agent_session_resume`, `agent_receipt_draft`) registered, allowlisted, capability-granted, in `commands.json` and typed in `CommandClient`; the new wire shapes are hand-mirrored in `lib/agent/wire.ts` (the new types are not in the ts-rs export set — §9). |

Captures (committed, `docs/evidence/b8.8/`): `ide-agents.png` (updated: the Chat/Review/Changes panel
with Review open), `ide-agent-changes.png`, `ide-agent-mcp-trust.png`,
`ide-terminal-agents.png` (updated: AGENTS strip + tagged agent tab), `ide-terminal-launcher.png`.
Total 155,293 bytes (5 PNGs, written by `e2e/b8.8.captures.spec.ts` from the production bundle).

## 3. The no-cut check

The old 35-capture list names `ide-agents` and `ide-terminal-agents`; both are **updated** in this
phase and committed above. The terminal launcher capture is the phase's own
`ide-terminal-launcher.png` (the B8.2 committed capture named `ide-terminal-launcher` is unchanged —
running the B8.2 capture suite was deliberately not done, see §9). The new `ide-agent-*` captures
cover the Review/Changes halves the old single `ide-agents` capture could not show.

## 4. Engine tests `[VERIFIED]`

| command | result |
| --- | --- |
| `cargo test -p codedon-agents --lib workflow` | **20 passed** (presets, snippet forms/TOML escaping, merge beside other servers, unchanged merge, invalid/oversized refusal, VCS + `.env` path refusals, backup names, policy flags, launch/resume argv, adapter pins/argv, receipt draft bounds). |
| `cargo test -p codedond --test agents_workflow` | **9 passed / 15.5 s** against the real `codedond` binary: preset catalogue with an empty `PATH` (8 rows, none detected, nothing launched), MCP wiring (project + global + TOML + generic, token never in a snippet), config writer over a real workspace (400 without `overwrite`, merge preserving other servers + `keepMe`, backup bytes equal the previous file, unparseable refusal, Codex/aider snippet-only), review + hunk accept/revert on a real `git init` repo (summary counts, 2 hunks, accept stages one, revert discards the worktree hunk, `unstage` = 400), adapter install through `codedon-fake-npm` (argv equals the matrix, `.bin` shim created, second install 409 `agent_adapter_ready`, unknown pin 404, status sees it), failed npm → 502 `agent_install_failed` with the E404 tail, **history and resume across a real engine restart** (history row persisted, transcript readable, `session/load` starts a new session with `resume_mode:"load"`, replay 409 `agent_load_unsupported`, unknown 404), receipt draft (draft/not verified/13 bytes/digest, empty command 400), and the step-10 family still answering. |
| `cargo test -p codedon-api --test contract` | **8 passed, 1 ignored** at revision 18 (digest above; routes/error-vocabulary goldens re-blessed). |
| `cargo test -p codedond --test core` | **10 passed** — the route/revision guard was stale at 16/178 and is updated to **18/217** in `crates/engine/tests/core.rs`. |
| `cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings` | **4 passed** (registry = allowlist = capability; commands.json current; the 12 new commands were added in the allowlist's order). |
| `cargo test --workspace` | **green (exit 0)** on the retry with `CARGO_BUILD_JOBS=2`. Two environment-side issues were fixed before it passed: the first run crashed `rustc` while linking many targets in parallel (`STATUS_STACK_BUFFER_OVERRUN` + "rlib format" follow-ons — resource exhaustion, not a test failure), and the two stale MCP tool-count assertions (`crates/engine/src/http/mcp.rs` unit test 32→37; the real-binary verify test needed `cargo build -p codedon-mcp --bins` so the spawned sibling binary matched the new surface). Both were B8.7's tool-count change; the counts are now consistent. |

## 5. UI tests `[VERIFIED]`

| command | result |
| --- | --- |
| `pnpm exec vitest run src/lib/agent/__tests__/workflow.test.ts` | **17 passed** — tabs, shell quoting/argv lines, launch/resume lines (no invented flags), preset rows, MCP wiring/trust dialog text, attribution labels, accept/revert vocabulary, history resume eligibility, adapter install state, config result, receipt draft. |
| `pnpm exec vitest run src/lib/terminal/__tests__/session.test.ts` | **15 passed** — the B8.2 status/inbox/launcher cases plus 3 new preset-launcher cases: the interactive CLI (not the ACP adapter) is launched from the resolved path, the resume row is only on documented CLIs, shell first / custom last. |
| `pnpm exec vitest run src/components/__tests__/agentPanel.test.tsx` | **8 passed** — the existing panel journey (fake client extended with the 12 new commands) plus the MCP and receipt sections under Changes. |
| `pnpm test` (full) | **386 tests / 36 files green** after B8.7 added its 17 wrappers to the command-client drift map in the shared test (the last failure was theirs, fixed by them). |
| `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check` | green (three tsc projects; eslint 0; prettier clean). |
| `pnpm licenses:check`, `pnpm third-party:web:check` | green (79 shipped / 285 total packages within the allowlist; npm audit trail matches the graph). |
| `pnpm exec playwright test e2e/b8.8.agents.spec.ts` | **6/6 Chromium and 6/6 WebKit** (`ide-agents` tabs + axe 0; review snapshot/attribution/accept+revert with the recorded `agent_review_hunk_decision` bodies; MCP trust dialog names `.mcp.json` + local privileges, writes, shows the backup, recorded `agent_config_write` with `confirm:"write"`; history Resume records `mode:"load"`, adapter Install records `codex-acp`; receipt draft shows SHA-256 + "not a receipt"; terminal launcher lists presets + resume and the AGENTS strip tags the launched tab). |
| `pnpm exec playwright test e2e/agent.spec.ts e2e/terminal.spec.ts` | **24/24 both browsers** after the two B8.2/B8.7-era assertions were updated for the renamed tabs/launcher preset (`agent.spec` opens Changes → MCP server; `terminal.spec` expects the CLI preset path `C:/bin/claude.cmd` and scopes the AGENTS strip). |
| captures | `pnpm exec playwright test e2e/b8.8.captures.spec.ts` → 3 passed; the 5 PNGs in §2. |

Not exercised: a **real** CLI in a **real** PTY from the new preset rows (the Playwright bridge is
the command layer; the dock's daemon path is B8.2's real-daemon gate), and a real npm network
install (the fake npm matrix is the gate; a live install is an operator action). Both are stated
gaps, not claims.

## 6. Security/trust statements (what the code enforces)

- **The engine still never launches a terminal preset.** Detection executes `<cli> --version`
  (3 s bound) and nothing else; the PTY is the daemon's (B8.2).
- **Global configuration is never written.** Codex's `~/.codex/config.toml`, omp's and the custom
  generic form are snippets; `scope:"global"` returns `written:false`.
- **Config writes are confined and merge-only**: target fixed per preset, inside the trusted,
  realpath-checked root; VCS internals and credential-shaped names refused; existing files need
  `overwrite:true` and keep a `.bak-<UTC stamp>`; atomic write; 128 KiB cap; audited.
- **The MCP server record carries the token file path, never the token** (asserted over the wire in
  the engine test).
- **Install runs exactly the pinned argv** (`npm install --prefix … --no-audit --no-fund
  --save-exact <pin>`) with a 120 s bound and a bounded tail; it is the agent vendor's package,
  installed inside the opened workspace, audited.
- **A receipt draft is a draft**: `verified:false`, `status:"draft"`, SHA-256 over the bounded
  capture, and the note says it is not a receipt. Nothing upgrades it.
- **Resume never restarts silently** and refuses a live session; replay is refused rather than
  faking a transcript the engine never stored.

## 7. Honest remaining gaps (B8.8)

1. **Preset detection is not cached** per request (the old product cached 60 s). Each
   `/v1/agents/presets` call re-probes PATH; the launcher calls it once per open. Low impact, stated.
2. **Adapter install is synchronous, not a durable job.** The old product made it an in-process
   durable job. Here the request holds the bounded npm run (120 s) and returns its facts; it is not
   recoverable after an engine crash mid-install. Not claimed otherwise.
3. **The new wire types are not fixture-pinned.** The 26 types have no `contract/v1/golden` files;
   they are route-tested over the wire and round-tripped through the engine handlers (the revision-17
   projects precedent). The contract gate therefore guards routes/error vocabulary, not these field
   shapes; the TS side is a hand-mirrored projection, not ts-rs output.
4. **`cargo test --workspace` needed a capped-jobs retry** (§4) because the first parallel `rustc` link phase exhausted resources on this host; the green run is recorded. `bindings:check` cannot pass on an uncommitted tree by design (post-commit rule) — `bindings:export` was run and the shell drift test passes.
5. **The preset launch is plain CLI argv** (plus the documented MCP injection when the panel wrote a
   project config and the dock passes it): the terminal launcher does not yet append
   `--mcp-config <abs>` itself, because the launcher does not know whether the project file exists.
   The CLI's own project file discovery (Claude/opencode/Gemini/Cursor) covers the wired case. This
   is the one old-doc behaviour not re-created in the dock; the engine's `launch_argv` model with
   MCP injection exists and is unit-tested.
6. **The terminal receipt bridge uses the captured mirror** as the output; it is the dock's existing
   bounded capture (not a new recording). A tab whose mirror was never populated sends an empty
   output, and the draft says 0 bytes.
7. **No per-raise OS toast is proven end-to-end**: the dock calls `notification_show` once per
   deduped raise and shows the same line in the panel's live region; the Playwright bridge records
   the command but cannot show a real Windows toast.
8. **History `turns`/`last_stop`** are the observer's merged counters; the SQLite `agent_turns` rows
   remain the durable index (the sidecar is a view, not a second truth). A malformed sidecar reads
   as an empty rail rather than an error.
9. **The ACP Chat tab is the step-10 surface, not re-done.** B8.8's "Chat" is the existing
   transcript/permission/queue panel; the old product's chat renderer was not re-implemented.

**Follow-up 2026-12-03 (terminal-app gaps, `docs/gaps-terminal.md`).** §7 items 1, 2, 5 and 7 are now
closed by the terminal-app follow-up: preset detection has a bounded 60 s cache with an explicit
`refresh` bypass and honest cached/stale/error metadata; the adapter install is a durable
`adapter_install` B3 job (`202 Accepted`; progress is the job log, cancel/retry are the job routes;
fake-npm matrix + failure + cancel tests, plus an ignored real-npm operator test allowed to fail
honestly); the launcher runs the engine-computed `launch_argv` and appends the documented
`--mcp-config <abs>` only when the project file is actually wired (engine unit + real-binary tests,
and a bridge E2E); and the deduped `notification_show` raise is asserted end-to-end through the
Playwright bridge (one per tab/status). Still `[NOT RUN]`: a real Windows toast photographed in the
actual Tauri window — that remains a gate-4 real-webview item, not a claim.

## 8. Commands run (representative)

```text
cargo test -p codedon-agents --lib workflow                     # 20 passed
cargo test -p codedond --test agents_workflow                   # 9 passed
cargo test -p codedon-api --test contract                       # 8 passed, 1 ignored
cargo test -p codedond --test core                              # 10 passed
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings   # 4 passed
cargo fmt --all -- --check                                      # clean
cargo clippy -p codedon-agents -p codedond -p codedon-api --all-targets -- -D warnings  # clean
cd apps/codedon && pnpm test                                    # 386/386
pnpm typecheck && pnpm lint && pnpm fmt:check                   # clean
pnpm exec playwright test e2e/b8.8.agents.spec.ts               # 6/6 chromium, 6/6 webkit
pnpm exec playwright test e2e/b8.8.captures.spec.ts --project=chromium  # 3 passed
```

## 9. Uncommitted paths (this phase, integrated tree; no commit, no `git add -A`)

Engine/contract/crate (B8.8-owned):
`crates/agents/src/workflow.rs` (new), `crates/agents/src/bin/codedon-fake-npm.rs` (new),
`crates/agents/src/lib.rs`, `crates/agents/src/adapters.rs`, `crates/agents/Cargo.toml`,
`crates/api/src/agents_workflow.rs` (new), `crates/api/src/lib.rs`, `crates/api/src/routes.rs`,
`crates/api/src/contract.rs`, `crates/engine/src/http/agents_workflow.rs` (new),
`crates/engine/src/http/mod.rs`, `crates/engine/src/http/mcp.rs`, `crates/engine/src/agents.rs`,
`crates/engine/tests/agents_workflow.rs` (new), `crates/engine/tests/core.rs`,
`contract/v1/VERSION`, `contract/v1/CHANGELOG.md`, `contract/v1/schema.json`,
`contract/v1/golden/{Routes,ContractInfo,ErrorCodeVocabulary,HealthResponse,HealthResponseWithCore}.json`.

UI/shell (B8.8-owned):
`apps/codedon/src/components/agent/AgentPanel.tsx`, `apps/codedon/src/components/terminal/TerminalDock.tsx`,
`apps/codedon/src/components/AppShell.tsx`, `apps/codedon/src/lib/agent/workflow.ts` (new),
`apps/codedon/src/lib/agent/wire.ts`, `apps/codedon/src/lib/agent/__tests__/workflow.test.ts` (new),
`apps/codedon/src/lib/api/commands.ts`, `apps/codedon/src/lib/api/__tests__/commandClient.test.ts`,
`apps/codedon/src/lib/terminal/session.ts`, `apps/codedon/src/lib/terminal/__tests__/session.test.ts`,
`apps/codedon/src/components/__tests__/agentPanel.test.tsx`,
`apps/codedon/src-tauri/src/commands/agents.rs`, `apps/codedon/src-tauri/src/commands/mod.rs`,
`apps/codedon/src-tauri/src/commands/allowlist.rs`, `apps/codedon/src-tauri/capabilities/main.json`,
`apps/codedon/src-tauri/tests/bindings.rs`, `apps/codedon/src/lib/api/generated/commands.json`,
`apps/codedon/e2e/b8.8.agents.spec.ts` (new), `apps/codedon/e2e/b8.8.captures.spec.ts` (new),
`apps/codedon/e2e/bridge.ts`, `apps/codedon/e2e/agent.spec.ts`, `apps/codedon/e2e/terminal.spec.ts`,
`docs/evidence/b8.8/` (5 new PNGs, 155,293 bytes), `docs/scaffold-b8.8-evidence.md` (this file),
`docs/PARITY-GAPS.md`.

Shared with B8.7 in the same uncommitted tree (not this phase's authorship):
`apps/codedon/src/lib/api/generated/commands.json` also carries the 17 B8.7 commands;
`crates/api/src/{routes,lib,error}.rs`, `contract/v1/*`, `crates/engine/src/http/mod.rs` carry
B8.7's rev-17 additions; `crates/mcp/src/server.rs`, `docs/PARITY-GAPS.md`,
`docs/scaffold-b8.7-evidence.md`, `docs/evidence/b8.7/`, `crates/api/src/projects.rs`,
`crates/engine/src/{b8.rs,http/projects.rs}`, `crates/engine/tests/projects.rs`,
`apps/codedon/src-tauri/src/commands/projects.rs`, `apps/codedon/src/components/projects/`,
`apps/codedon/src/lib/model/projects.ts`, its test, `RecordView.tsx`, `ActivityBar.tsx`,
`shellReducer.ts`, `e2e/library.spec.ts`, `e2e/b8.projects*.ts` are B8.7's.
