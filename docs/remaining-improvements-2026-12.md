# What remains — product improvement research (2026-12-07)

This is a research note, not a release document. Packaging, signing, update delivery and
distribution are deliberately out of scope.

Method: three read-only audits — repository gap notes, runtime/reliability review, and current
peer-product research — followed by code verification of the highest-risk findings. Findings marked
**verified** were checked against source; **audit** findings are credible but still need a probe.

Current tree at the end of this pass: contract revision 46, 320 routes, 733 goldens.

---

## P0 — correctness and safety (fix before adding more surface)

### 1. The B3 orphan reaper can delete a live staged agent session's working tree

**Verified.** Agent stages are created at `<data>/stages/stage-<ulid>/tree`
(`crates/agents/src/sandbox.rs:55`), the same root B3 stages use. The idle reaper deletes any
directory under `<data>/stages` that no `sandbox_stages` row names, after a 10-minute grace
(`crates/core/src/stage.rs:2937-2993`), and it runs every 10 minutes while serving
(`crates/engine/src/serve.rs:385`). Agent stages never write a `sandbox_stages` row:
the only `UpsertStage` writers are the `/v1/stages` service (`crates/engine/src/b3/stages.rs`).
Staged sessions are the UI default (`apps/codedon/src/components/agent/AgentPanel.tsx:145`).

A long-running or idle staged agent loses its cwd: adapter writes fail, `diff` swallows the
`read_dir` error as empty, and Apply can return `changed: []`. The user sees no error and the work is
gone. **Fix:** move agent stages under their own root, or persist them in the reaper's known set.
Add a test that backdates a live stage across a sweep.

### 2. The advertised 30-minute turn clock is never enforced

**Verified.** `TURN_TIMEOUT = 30 min` exists and is echoed in `/v1/agents/limits`
(`crates/agents/src/service.rs:60,1242`), but `start_prompt` awaits the adapter future with no
deadline (`crates/agents/src/service.rs:2030-2053`). The supervisor only reaps Idle sessions
(`:1295-1344`); it has no in-turn watchdog, and `cancel` only sends ACP's cancel notification
(`:711-725`).

A hung adapter or dead MCP server pins a session in `Prompting` forever; the queue refuses direct
prompts, the slot stays held, and the UI's turn clock is a claim the engine does not keep. **Fix:**
wrap the prompt future in `timeout(turn_timeout)` and kill/settle on expiry, or remove the claim from
the limits payload.

### 3. Expired permission cards remain answerable and can write a false "allow" audit row

**Verified.** On `pending_permission_timeout`, the handler answers the adapter with
`Decision::Unavailable` (`crates/agents/src/service.rs:2402-2407`) but does not remove the entry from
`runtime.pending` (inserted at `:2375-2385`). The sender is dead. `answer_permission` later removes
the entry, writes an audit record with the user's decision, and returns success (`:902-947`) even
though `sender.send` fails (`:946`).

A user returning after 10 minutes can press Allow on a card the adapter already treated as cancelled;
the audit log then records a grant that never happened. **Fix:** remove on timeout, emit/audit
`unavailable`, and reject answers for unknown/expired ids.

### 4. Turn evidence can stitch two different turns — and receipts inherit the mix

**Verified.** `turn_evidence` takes the newest event with `started_at` and the newest with
`stop_reason` independently (`crates/agents/src/service.rs:1035-1042`), then builds one payload from
the settle event and `start`/`prompt_sha256` from the newest start. `transcript_sha256` and
`tool_calls` are whole-session facts (`:1077-1104`).

If evidence is read after a new turn starts, a receipt can bind turn-1's id/stop reason to turn-2's
prompt digest and a transcript hash that includes both turns. This undermines the product's core
receipt claim. **Fix:** correlate both events by `turn_id`; record a per-turn transcript range/offset,
or explicitly name the digest "session transcript" and stop binding it as a turn fact.

### 5. The session limit is global, and exited/halted/closed sessions never free it

**Verified.** The advertised `sessions_per_workspace` (`crates/agents/src/service.rs:65-66`,
`crates/engine/src/agents.rs:556-577`) is counted over **all** sessions with no workspace filter
(`service.rs:455-477`). `holds_slot()` is true for every state except `Closed`
(`crates/model/src/agent.rs:91-93`); the idle reaper turns sessions into `Halted` after 15 minutes
(`service.rs:1319-1336`), and `close()` never removes the handle from the map or clears its ring
(`:729-764`). Default limit is **4** (`:66`).

Four crashes/idle halts wedge every future agent start, and closed sessions keep their event rings and
pending maps. **Fix:** count per workspace, evict `Closed`/`Halted` handles (or add a forget route),
clear ring/pending on close.

### 6. Backpressure holes around agent events, job logs and transcript I/O

**Verified (mechanism); impact needs measurement.** The observer channel is unbounded
(`crates/engine/src/agents.rs:602`); every agent event is republished to the shared 4,096-frame SSE
ring (`:905`, `crates/core/src/event.rs:53-58`), so one verbose adapter turn can evict SCM/file/job
frames. Job output goes through an unbounded `LogChunk` channel into synchronous log writes
(`crates/jobs/src/runner.rs:780,985`). Transcript append is synchronous per event while holding the
session lock (`crates/agents/src/jsonl.rs:44-59`), and `turn_evidence` reads/parses the whole
untrimmed transcript under that lock (`service.rs:1077-1102`).

A fast job can grow memory while its log file stays at 500 KB; a multi-hour transcript makes evidence
and receipt creation block the session and a tokio worker. **Fix:** bounded channels with explicit
drop counters, `spawn_blocking` for log/transcript I/O, coalesced agent SSE frames, capped/rotated
transcript.

### 7. The permission matrix trusts adapter-supplied locations (documented, but easy to misread)

**Verified.** `inside_cwd` is derived only from the adapter's reported tool-call locations
(`crates/agents/src/service.rs:2308-2329`), and `workspace-write` auto-allows an inside write
(`crates/agents/src/policy.rs:148-156,189-204`). The fs gate covers only the adapter's optional
`fs/*` callbacks; the adapter's own file APIs are not confined (`crates/agents/src/fs_gate.rs:1-8`).
The banner can read as a confinement claim. **Fix:** prompt for writes unless the engine-mediated
gate performed the write, or make the trusted-adapter nuance explicit in the permission UX.

---

## P1 — daily-use capability gaps

These are visible in ordinary work; none is a packaging issue.

| # | Gap | Evidence | Size |
| --- | --- | --- | --- |
| 1 | **No in-app merge/rebase/cherry-pick start.** Pull is fast-forward-only; a diverged branch tells the user to reconcile, and the otherwise complete merge editor can only open after a terminal merge. | `crates/core/src/git.rs:4385-4390`; `apps/codedon/src/components/scm/ScmRemote.tsx:380`; no `merge`/`rebase`/`cherry-pick` start in `contract/v1/golden/Routes.json` | M |
| 2 | **No revert/undo of a commit.** Product direction explicitly lists it; no route or SCM action. | `docs/ux-product-direction.md:28`; `apps/codedon/src/lib/scm/model.ts:559,846` | M |
| 3 | **Code-lens Debug blocks a request for up to 180 s with no job, progress or cancel.** | `crates/engine/src/debug_lens.rs:33`; awaited inline at `crates/engine/src/services.rs:2160-2185`; `apps/codedon/src/components/Editor.tsx:258` | M |
| 4 | **SCM history/blame UI exposes little of the engine.** No branch/date filter in UI, no blame-at-rev, no commit-to-commit diff, though the API accepts branch/path/rev. | `apps/codedon/src/components/scm/ScmHistory.tsx:46`; `ScmBlame.tsx:34`; `crates/api/src/git.rs:894-960`; `docs/gaps-scm-lines.md:155` | M |
| 5 | **Large conflicts cannot be merged in-app.** Above 512 KiB per side / 1 MiB total, only keep-ours/theirs/delete. | `crates/core/src/git.rs:150-152`; `docs/gaps-merge-remaining.md:188` | M |
| 6 | **Project Test is Cargo-only.** The library → project build/test loop refuses Node/Python/Go. | `crates/engine/src/b3/checks.rs:91`; `docs/gaps-scrapbook-project.md:211-215` | M |
| 7 | **Export PDFs mangle non-Latin text.** Scrapbook/repo reports use WinAnsi base-14 fonts; the library report already embeds Unicode Typst fonts. | `crates/engine/src/scrapbook_report.rs:12-13,462-466`; `docs/gaps-scrapbook-project.md:205-208` | S-M |
| 8 | **Tab close "×" is mouse-only.** It is `aria-hidden` and outside the roving-focus model; keyboard routes exist but the visible control is not announced/focusable. | `apps/codedon/src/components/editor/EditorWorkspace.tsx:228-229`; `docs/ux-refinement.md:221-224` | S |
| 9 | **Terminal focus intent is recorded but never applied.** An agent/CLI says "focus recorded"; the shell does nothing. | `crates/engine/src/http/terminal.rs:739`; `crates/mcp/src/server.rs:770-780`; no consumer in `apps/codedon` | S |
| 10 | **DAP compounds are skipped on import and `startDebugging` is unsupported.** Standard client+server configs cannot start. | `crates/engine/src/dap.rs:3242-3245`; `docs/gaps-dap.md:168-190` | M |
| 11 | **Tags are HEAD-only in the UI; submodule actions are not jobs.** Cannot tag an older commit; slow submodule work has no log/cancel. | `docs/gaps-git-tags-worktrees.md:151-167`; `docs/manual/09-scm.typ:84` | S-M |
| 12 | **Crashed applies can leave `.codedon-apply.tmp` files in the repo root**, visible in `git status`. | `crates/core/src/stage.rs:1369`; `docs/gaps-perf.md:586-589` | S |

Also confirmed but lower priority: thread-per-event transcript writes; blocking adapter probes on
request paths; terminal shell blocks its main thread and has deadline-less daemon RPCs
(`apps/codedon/src-tauri/src/terminal/mod.rs:321-440`; `crates/terminal/src/client.rs:399-425`).

---

## P2 — 2026 table stakes vs peers

The peer survey found these are now expected, not differentiating:

- inline/selection chat in the editor
- plan-then-apply with an editable plan artifact
- checkpoints that restore code **and** conversation
- permission/autonomy modes (ask / bypass / autopilot)
- MCP installable from an in-editor registry
- multi-vendor model picker with reasoning effort
- at least one level of subagents
- repo rules/instructions and reusable skills/slash commands
- background or parallel agent execution, usually isolated by git worktree
- session list with history/resume
- agent terminal commands with captured output

Codedon already has strong versions of: ACP agent hosting, durable terminal sessions, queue,
permissions, hunk review, receipts, evidence, durable attention, checkpoints, debugger/LSP/git depth.
The missing table-stakes areas are mainly **editor-side inline chat**, **model selection**, **plan
artifacts**, **subagent visibility**, **background/parallel agents**, **MCP registry UX**,
**rules/skills/hooks**, **remote/SSH**, **local models**, and **screen-reader-grade agent mode**.

**Still-differentiating territory** the peer survey identified:

1. A per-change **evidence ledger** (claim → diff → command → exit code → test/debug output → hash)
   that is reviewable and verifiable after the session. Codedon is closest here; fix P0 #4 first.
2. A **deterministic offline mode with an egress ledger** — a per-connection record proving what did
   and did not leave the machine, switchable to zero-network. No surveyed product owns this.
3. **Multi-root / cross-repo agent sessions** with one evidence stream. VS Code's Agents window
   explicitly lacks multi-root support; Codex/Grok route around it with projects.
4. **Attribution-aware merge** — hunk-level agent provenance and conflict explanation, rather than
   handing the human a raw git conflict after parallel agents.
5. **Verification as a first-class object** — a re-runnable test/debug run attached to a change, not
   unstructured transcript text.

Key sources: [ACP registry](https://zed.dev/blog/acp-registry), [VS Code agent sandboxing](https://code.visualstudio.com/docs/agents/run/agent-sandboxing), [Claude Code checkpoints](https://code.claude.com/docs/en/checkpointing), [VS Code review & undo](https://code.visualstudio.com/docs/agents/run/review-code-edits), [Zed parallel agents](https://zed.dev/blog/parallel-agents), [Codex app](https://openai.com/index/introducing-the-codex-app/), [IntelliJ agentic debugging](https://www.jetbrains.com/help/idea/agentic-debugging.html), [Warp full terminal use](https://docs.warp.dev/agents/capabilities/full-terminal-use/), [Zed local models](https://zed.dev/blog/local-ai-in-zed), [Claude Code accessibility](https://code.claude.com/docs/en/accessibility), [Entire CLI](https://www.thoughtworks.com/radar/tools/entire-cli).

---

## What is *not* a gap anymore (stale notes)

These are still described as missing in older documents but are landed; do not reopen them:

- `raw_input_sha256` argument hashes — contract rev 41 (`crates/api/src/agents.rs:473-475`).
- settled-action policy replay — contract rev 42 (`crates/engine/src/http/agents.rs:63-95`).
- inlay-hint acceptance — engine edit-plan + editor menu (contract rev 26).
- branch delete/rename, `git am` abort/continue.
- tab preview/pin and the Work hub IA.

Documented and acceptable limits (not bugs): minimap monochrome/T1-only; regex search is a bounded
scan that reports truncation; in-process terminal fallback is not durable; changed-paths attribution
is heuristic; ACP has no built-in per-tool duration; DAP adapters are digest-pinned installs, not
bundled; receipt sealing needs a trusted key.

---

## Suggested order

1. **P0 correctness:** live-stage reaper, turn clock, permission expiry, turn-evidence correlation,
   session cap/eviction.
2. **P0 backpressure:** bounded observer/job channels, coalesced agent SSE, blocking transcript/log
   I/O, capped transcript.
3. **P1 daily Git/agent work:** merge/rebase/cherry-pick start, commit revert, code-lens Debug job,
   history/blame depth, large-conflict handling.
4. **P1 small trust/polish:** tab close a11y, terminal focus application, PDF Unicode, DAP compounds,
   tag target selector, `.codedon-apply.tmp` cleanup.
5. **P2 wedge:** protect evidence integrity, then build the offline/egress ledger and cross-repo
   evidence stream.

Residual validation risk: real WebView2/WKWebView automation and real screen-reader runs are still
`[NOT RUN]`; Chromium/WebKit Playwright are proxies, and no macOS launch has been recorded.


---

## Status after the 2026-12-07 fix pass

P0 findings 1–5 are fixed, with regression tests:

1. Agent stages live under `<data>/agent-stages/<id>/tree`, outside the B3 reaper root; a sweep test
   backdates a live stage and proves it survives.
2. The turn clock is enforced by `tokio::time::timeout`; a hung adapter settles as a failed/halted
   turn (`slow:` / `hang` fake-adapter tests).
3. An expired permission is removed, audited as `unavailable`, and a late answer is refused.
4. Evidence correlates start/settle by `turn_id`, hashes the turn's transcript sequence range, and
   returns `None` while the first turn is still unsettled.
5. Session slots are counted per workspace and only `Starting|Idle|Prompting` hold one; closing frees
   it.

P0.6 is fixed: the observer's high-volume event path and job-log channels are bounded, `agent.event`
SSE is coalesced to 250 ms, the transcript is capped at 128 MiB, and turn-evidence hashing runs
outside the session lock. Transcript appends run through a bounded per-session writer thread with a
flush barrier for evidence/close, and job-log file writes run on a dedicated blocking worker.

P0.7 is a wording fix: the UI now says the adapter *reports* the location and that
`workspace-write` is not an OS sandbox. The consent model itself is unchanged by design.

P1 findings 1–12 are addressed: in-app merge/rebase/cherry-pick start and revert; code-lens Debug as
a durable cancellable job; History branch/path/date filters, blame-at-revision and
commit-to-commit diff; a raw-marker editor fallback for oversized conflicts; Project Test fallback
for non-Cargo ecosystems; Unicode-aware scrapbook/repo PDFs (Typst path when the base-14 renderer
cannot encode the text); reachable tab close; applied terminal focus requests; DAP compounds; tag
targets and submodule jobs; and startup reaping of `.codedon-apply.tmp` files.

The lower audit items are fixed: harness detection and the sandbox probe run off the async workers;
terminal list/wait/attach/write/resize/detach/kill/transcript/fallback commands run on blocking
workers; terminal daemon startup runs in a background thread so app boot never waits on it; and
control RPCs wait at most 10 s before a typed `terminal_daemon timed out` answer.

Residual limitations worth keeping visible:

* a `debug_lens` job's DAP session mapping is in memory; an engine restart reports
  `interrupted`/`debug_lens_session_lost` rather than fabricating a session;
* compound starts respect a separate 16/8 batch budget and report per-member refusals;
* submodule jobs have no typed refusal classification beyond phase/exit/log, and a cancelled
  `update` can leave a partly changed work tree (the UI says so and re-reads the repository);
* the Unicode PDF path is a plain-text Typst layout, not the styled base-14 layout;
* a timed-out control RPC leaves its daemon connection reader alive until the daemon closes or the
  process exits; the caller gets a typed timeout and the UI stays responsive, but the connection is
  not reset.
