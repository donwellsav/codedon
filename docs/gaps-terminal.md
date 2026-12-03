# gaps-terminal — the terminal-app gaps closed (and what is honestly left)

*2026-12-03, terminal-app follow-up. Scope: the terminal-only gaps recorded in
[`PARITY-GAPS.md`](PARITY-GAPS.md) rows 28–31/35 and §8's B8.2/B8.8 package rows, plus the
`scaffold-b8.2-evidence.md` §6 "not ported" list and `scaffold-b8.8-evidence.md` §7 items 1, 2, 5 and
7. Read those first: B8.2 mounted the terminal surface and B8.8 added the agent terminal layer; this
record closes the listed correctness/follow-up gaps around them.*

**The one-line result.** The launcher now runs the **exact** engine argv and appends the one
documented Claude Code `--mcp-config <abs>` injection only when the project `.mcp.json` is actually
wired (no invented flags for any other CLI); preset detection is a bounded 60 s cache with an
explicit Refresh bypass and honest cached/stale/error metadata; adapter install is a **durable B3
job** with progress/log/cancel/retry instead of a synchronous request; the terminal side list
navigates with `Alt+Shift+↑/↓` with accessible names and no conflict with `Alt+1…9`; agent
attention/exited while unfocused raises **one deduped** toast + `notification_show`, asserted
end-to-end through the bridge; and an unavailable daemon is now actionable — exact reason plus a
one-click **Start terminal daemon** using the same bounded resolver/staged spawn, with **no fake
in-process PTY**.

The wire changes ride the shared **revision 20** contract (`contract/v1/VERSION`):
`schema_revision=20`, digest `fnv1a128:1efdb17c47650727096f2ea9b05bf67a`, 238 route templates and
502 golden cases. Revision 20 also carries the concurrent library-depth 10 routes and their
goldens (listed in `contract/v1/CHANGELOG.md`); this phase adds no route template and no golden
case — it adds query fields and response fields on existing `/v1/agents` routes, and the
`AgentInstallResponse` shape change.

---

## 1. Launcher correctness: the exact argv, and the one documented injection

**What was wrong.** B8.8's launcher launched `[program, ...args_default]` and re-quoted it in the UI;
it never appended `--mcp-config`, so a wired project `.mcp.json` depended on a CLI's own discovery
(B8.8 evidence §7 item 5). The argv the UI displayed was also not the argv the engine had built.

**What this phase does.**

- The engine projects `AgentPresetView.launch_argv` — the **exact fresh-launch argv** — from the
  same pure model (`workflow::launch_with_mcp`) the rest of the launch path uses:
  `program` (or the detected absolute shim) + `args_default` + the preset's documented
  `mcp.launch_args` + the absolute project config path. `mcp_wired` is true only when the project
  config file exists, is ≤128 KiB, parses as JSON, and carries a `mcpServers.codedon` entry (the
  entry the config writer produced); `mcp_config_file` names the workspace-relative file.
- **Only Claude Code has a documented launch-time MCP flag.** Its `mcp.launch_args` is
  `["--mcp-config"]`; every other preset's `launch_args` is empty, so the injection code appends
  nothing even when a project file exists. That rule is a preset-table fact and is unit-tested
  (`crates/agents/src/workflow.rs`, engine `agents_workflow` tests).
- The launcher displays `argvLine(row.argv)` verbatim in the agent row and launches exactly that
  argv; the Agents panel's preset rows display the same `presetLaunchLine(preset)` and a
  "MCP … is wired" note. No flag is added in the UI.
- `GET /v1/agents/presets` gained the optional `workspace` query so the projection can check the
  real workspace; without it the rows still list, with no injection and `mcp_wired:false`.

**Proof.** `crates/engine/tests/agents_workflow.rs`
`a_wired_project_mcp_file_appends_only_the_documented_claude_injection` writes the file through the
real `POST /v1/agents/config` route, then asserts Claude's `launch_argv` equals
`["claude", "--mcp-config", "<abs>/.mcp.json"]` and that every other preset's argv carries no
`--mcp-config`; the plain-presets test asserts no injection without a workspace. Playwright:
`e2e/terminal.spec.ts` "shows the exact argv…" and "a wired project MCP file appends the documented
`--mcp-config` injection…" assert the exact text and the exact `terminal_attach` command in both
browsers.

## 2. Preset detection cache: bounded, refreshable, honest

**What was wrong.** B8.8 §7 item 1: every `/v1/agents/presets` request re-probed `PATH` with one
bounded `--version` per CLI; the old product cached for 60 s.

**What this phase does.**

- `PresetCache` in `crates/engine/src/http/agents_workflow.rs` holds **one** snapshot
  (`BTreeMap<preset id, CliDetection>`) with the probe instant. It is bounded by construction: one
  entry, a fixed eight-row model, a 60 s TTL (`PRESET_CACHE_TTL`).
- A normal request inside the TTL answers `detection: { cached:true, age_ms, ttl_ms, stale:false }`.
  Outside the TTL it re-probes and answers a fresh row.
- `?refresh=true` (the UI's Refresh button) bypasses the cache and re-probes. If that probe fails
  (the spawn-blocking probe panicked), the engine returns the **previous** rows with
  `stale:true` and the failure in `detection.error`; it never fabricates detection rows. With no
  previous snapshot a probe failure is a typed `internal` refusal.
- A per-row `version_timeout` already existed and stays: no version is guessed.
- UI: the launcher prints `presetDetectionLine(...)` ("detection cached 12 s ago · TTL 60 s ·
  Refresh re-probes PATH", "detection stale (rows … old): …", or "detection probed now") and has a
  labelled Refresh button; the Agents panel's Changes tab shows the same line and its own Refresh
  detection button. A fetch failure shows the failure sentence rather than an invented list.

**Proof.** Engine test `the_preset_catalogue_lists_eight_rows_and_never_launches_one` asserts the
first read is uncached, the second is cached with an age, and `refresh=true` is fresh. Vitest
`presetDetectionLine` covers fresh/cached/stale. Playwright asserts the cached line is visible and
that Refresh records an `agent_presets` call whose `query.refresh` is true.

## 3. Durable adapter install job (B3 jobs, not a synchronous run)

**What was wrong.** B8.8 §7 item 2: `POST /v1/agents/adapters/install` held the bounded npm run in
the request; a crash mid-install lost it, nothing streamed progress and cancel/retry did not exist.

**What this phase does.**

- The route keeps the cheap synchronous preflight — unknown pin (`404 agent_unknown_adapter`),
  already installed (`409 agent_adapter_ready`), npm missing (`503 agent_npm_missing`), untrusted
  workspace — because no work has started. Then it submits the exact pinned argv
  (`npm install --prefix <dir> --no-audit --no-fund --save-exact <pin>`, `CODEDON_NPM` respected) to
  the **B3 job runner** as kind `adapter_install` with the 120 s class timeout and returns
  `202 Accepted` with `AgentInstallResponse { adapter, job: JobView, command, install_dir, npm,
  note }`.
- Progress is the job's stdout/stderr log (`GET /v1/jobs/{id}/log`, 500 KB capped with a truncation
  marker); cancel is `POST /v1/jobs/{id}/cancel` (the runner kills the process tree); retry is
  `POST /v1/jobs/{id}/retry` (the stored argv/cwd); a crash settles `interrupted` through the B3
  recovery, not a silent loss. A post-settle watcher invalidates the ACP registry's detection cache
  and audits `agent.adapter.install` with the final phase/exit facts.
- UI: Install now shows an **Install job** section with the phase, elapsed time, bounded log bytes,
  the exact argv, the install dir, and Cancel/Retry while/after it runs. It polls `job_get` +
  `job_log_chunk` at 1 s while queued/running, and re-reads `agent_adapters` when it settles so the
  binary appears without a restart.

**Proof.** Engine `agents_workflow`:
`adapter_install_is_a_durable_job_that_runs_the_pinned_argv` (202 + job kind + exact argv recorded by
the fake npm + job log contains its output + the settled adapter status), 
`a_failed_install_is_a_failed_job_with_the_bounded_log_tail` (exit 7, failed phase, error named,
E404 in the job log), and `an_install_job_can_be_cancelled_through_the_job_route` (20 s sleeping fake
npm, cancel route, `cancelled` phase). The real network install is an **opt-in operator gate**:
`a_real_npm_install_reports_its_outcome_honestly` is `#[ignore]`d and passes when npm is missing or
the install fails honestly — it refuses a fake success. Playwright (b8.8 suite) asserts the job
phase/log polling after clicking Install; Vitest covers `installJobModel`/`jobProgressLine`.

**Honest limits.** The job log is the npm process output (never the whole request response); an
install started before a crash is `interrupted` (B3) and is re-run from Retry, not resumed; the
post-settle cache invalidation covers the submitted job (a retried job's own settle invalidates
lazily through the file-based adapters probe). A real npm download remains an operator action, not
a CI gate.

## 4. Side-list keyboard navigation

**What was wrong.** B8.2 §6 and PARITY-GAPS row 35: the vertical side list existed and `Alt+1…9`
selected by position, but `Alt+Shift+↑/↓` (the old panel's step-through) was not ported.

**What this phase does.**

- `sideListTarget(tabs, activeTabId, "up"|"down")` is a pure, wrapping step (no index arithmetic in
  the component); `sideTabAccessibleName(row)` gives every side row a label with its kind and status
  **word** (never a colour-only signal).
- The dock's capture-phase handler owns `Alt+Shift+↑/↓` while the layout is vertical: it selects the
  target tab, moves DOM focus to that row, and announces it; it is a distinct chord from `Alt+1…9`
  (the digit branch now requires `!event.shiftKey`), and when the list is horizontal the chord is
  left to the terminal. The gate values are read through refs so a chord in the same frame as a
  restore still acts on the current tabs.

**Proof.** Vitest `sideListTarget`/`sideTabAccessibleName` cases. Playwright (both browsers)
"moves the side-list selection and focus with Alt+Shift+↑/↓" asserts the pressed row, the focused
row's accessible name, the wrap direction, and that `Alt+5` still selects by position; the capture
`docs/evidence/b8.2/ide-terminal-side-tabs.png` is refreshed.

## 5. Notifications / toasts end-to-end

**What was wrong.** B8.8 §7 item 7: the dock called `notification_show` once per deduped raise, but
no test drove the dedupe; the old product's inbox/toast pair was only asserted at the model level.

**What this phase does.**

- `unfocusedNotice(tab, activeTabId)` is the pure raise model: an **agent/app** tab that is
  `attention`, `exited` or `done` while not active raises one notice with key `tabId:status`; a
  shell, the active tab and quiet statuses raise nothing. The dock keeps the raised-key set and
  calls `notification_show` once per key, plus one in-panel live-region line.
- The e2e bridge exposes a test-only mutator (`__CODEDON_E2E_SET_TERMINAL_STATUS__`) so a test can
  change the seeded daemon facts between the panel's 4 s polls, exactly as a real agent would.

**Proof.** Vitest `unfocusedNotice` (dedupe key, agent-only, active/quiet/shell exclusions, distinct
exit notice). Playwright "raises once for attention and once for the exit, never on every poll"
seeds a blocked agent tab, focuses the shell tab, asserts **one** `notification_show` for
`Claude Code: needs you`, waits a further poll interval to prove no second raise, then flips the
session to exited and asserts exactly one more (`Claude Code: exited`), total two.

**Honest limit.** The bridge records the real `notification_show` call but cannot photograph a real
Windows toast: that needs the real Tauri window and remains a gate-4 `[NOT RUN]` item
(`docs/parity/WEBVIEW-A11Y.md`).

## 6. In-process PTY fallback: the decision, and the shipped alternative

> **Superseded 2026-12-03 — a real in-process PTY fallback now ships.** See
> [`gaps-terminal-fallback.md`](gaps-terminal-fallback.md) §1: when no daemon is available the
> shell opens a real PTY through the vendored `terminald` session (`portable-pty` +
> `alacritty_terminal`), reports `backend: in-process` with its exact reason and the "not durable"
> limit, and keeps the one-click **Start terminal daemon**. The historical reasoning below is kept
> for context; its "no in-process PTY" conclusion is no longer the product behaviour.

Two options were allowed: a real in-process PTY fallback, or an actionable failure with a one-click
daemon start and the exact reason. The second was chosen, deliberately and stated:

- A real in-process PTY would be a second terminal implementation with different durability,
  snapshot, reattach and secure-channel semantics from `codedon-terminald` — exactly the "second
  PTY" B8.2 §2 rules out, and it would make the app's reattach/restore model quietly untrue.
- Instead, when the shell's bounded attach-or-spawn probe reports unavailable, the dock shows a
  `role="alert"` panel with the **exact** `unavailable_reason` (e.g. "no codedon-terminald
  executable found (nor staged, beside the app, or on PATH)"), the sentence that this build has no
  in-process PTY, and a **Start terminal daemon** button. The button calls a new
  `terminal_start_daemon` Tauri command that re-runs the same `TerminalManager::start` resolution
  (staged build by content hash → beside the app → `PATH`, 10 s readiness bound) and returns the
  new honest status; on success the panes remount and reattach their durable sessions, on failure
  the new exact reason is shown. Nothing is faked and no command bypasses the daemon contract.

**Proof.** Tauri `terminal::TerminalState::restart` (unit-level resolution path) + Playwright
"daemon unavailable: actionable, never faked in-process" with the bridge's unavailable fixture:
asserts the exact reason, the no-in-process sentence, the recorded `terminal_start_daemon` call and
the daemon line after the click. `cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml`
covers the shell crate; the bindings allowlist/capability tests cover the new command.

## 7. Gates run

Command results from this host (Windows 11, Rust 1.99.0, Node 26, Playwright Chromium+WebKit):

```text
# Rust (see §8 for the exact commands)
cargo check -p codedon-api -p codedon-agents --all-targets          PASS
cargo check -p codedond                                             PASS
cargo test -p codedon-api --test contract                            PASS 8 + 1 ignored (238 routes, revision 20)
cargo test -p codedond --test agents_workflow                        PASS 11 + 1 ignored (real npm operator gate)
cargo test -p codedond --test core                                   PASS 10 (revision 20, 238 routes)
cargo test -p codedon-agents --lib                                   PASS (workflow incl. launch_with_mcp)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings   PASS 4
cargo fmt --all -- --check                                           PASS
cargo clippy --workspace --all-targets -- -D warnings                PASS
cargo test --workspace                                               PASS (exit 0)
cargo deny check                                                     PASS
python tools/check_dag.py                                            PASS

# UI
pnpm typecheck                                                       PASS (3 tsc projects)
pnpm lint                                                            PASS (eslint 0)
pnpm test                                                            PASS 418/418 (38 files)
pnpm exec playwright test e2e/terminal.spec.ts                       PASS 26/26 (13 tests × Chromium+WebKit, axe 0)
pnpm exec playwright test e2e/b8.8.agents.spec.ts                    PASS 6/6 per browser
pnpm exec playwright test e2e/terminal.captures.spec.ts --project=chromium  refreshed launcher/side-tabs captures
pnpm exec playwright test e2e/parity.captures.spec.ts --project=chromium    refreshed parity terminal captures
```

The numbers in §7.2 are filled from the final run of this tree; a checker should re-run the listed
commands rather than trust a sentence.

### 7.1 Lint/clippy/deny/DAG/licence/THIRD_PARTY/UI gates

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` (exit 0), `cargo deny check` (licenses/bans/advisories/sources),
`python tools/check_dag.py`, `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`,
`pnpm licenses:check` and `pnpm third-party:web:check` all pass on the integrated tree. One
cross-phase one-line clippy fix (`repo.updated_at.clone()` → `repo.updated_at` in
`crates/engine/src/b8.rs`) was needed to unblock the shared `-D warnings` gate; it is a `Copy`-value
fix, not a behaviour change, and is called out in the hand-off because it touches the concurrent
library phase's file. `bindings:check` is a post-commit rule by design; `bindings:export` was run,
and the committed `commands.json` now carries `agent_presets(args: query)` and
`terminal_start_daemon`.

### 7.2 Playwright detail

`e2e/terminal.spec.ts` grew from 8 to **13 tests** by adding: exact-argv detection line + Refresh
bypass; wired `--mcp-config` injection; side-list `Alt+Shift+↑/↓`; notification dedupe;
daemon-unavailable one-click start. All 13 pass in Chromium and all 13 in WebKit (26/26 across the
two projects). `e2e/b8.8.agents.spec.ts` still passes with the install test now asserting the
durable job phase and log instead of a synchronous result.

## 8. Captures

- `docs/evidence/b8.2/ide-terminal-launcher.png` — refreshed: the launcher now shows the detection
  cache line, the Refresh button and each agent's exact argv on its own line.
- `docs/evidence/b8.2/ide-terminal-side-tabs.png` — refreshed: accessible names + the arrow chord
  selection state.
- `docs/evidence/parity/ide-terminal-launcher.{png,aria.txt}` — refreshed through
  `e2e/parity.captures.spec.ts` (the 35-surface parity artefact for the old `ide-terminal-launcher`).
- `docs/evidence/parity/ide-terminal-side-tabs.{png,aria.txt}` and the aria snapshots of the other
  terminal surfaces were refreshed by the same parity run (accessible names/status text changed).
  The parity run also refreshes the shared 35-surface set, so unrelated surfaces' captures in that
  directory reflect the current integrated build (the concurrent library UI included).

## 9. Honest remaining gaps

1. **A real Windows toast is not photographed.** The bridge proves the deduped `notification_show`
   call and the in-panel line; a real OS toast requires the real Tauri window (gate-4
   `[NOT RUN]` in `docs/parity/WEBVIEW-A11Y.md`), not a claim.
2. **No real npm network install in CI.** It is an explicit `#[ignore]`d operator gate, allowed to
   fail honestly; the fake-npm matrix is the deterministic gate.
3. **The detection cache is process-local** (one snapshot, 60 s). A CLI installed while the app
   runs appears on the next TTL expiry or a Refresh; that is the documented cache behavior, not a
   silent re-probe.
4. **~~No in-process PTY fallback by decision~~ — superseded 2026-12-03.** The shipped path is now
   the real in-process PTY fallback (the vendored `terminald` session) with honest
   `backend: in-process` diagnostics and the one-click daemon start preserved; see
   [`gaps-terminal-fallback.md`](gaps-terminal-fallback.md) §1. A daemon that cannot start (no
   executable anywhere) still leaves the fallback's exact reason visible.
5. **~~The launcher's argv is passed as a shell-quoted command line~~ — closed 2026-12-03.** The
   launcher now sends the verbatim argv over terminald protocol minor 4 (`exec-argv-v1`); the
   persistence record also carries the array. See
   [`gaps-terminal-fallback.md`](gaps-terminal-fallback.md) §2.

## 10. File map (this phase)

Engine/crate/contract:
`crates/agents/src/workflow.rs` (launch_with_mcp), `crates/api/src/agents_workflow.rs` (query,
detection, launch fields, job-shaped install response, `AgentPresetDetectionView`),
`crates/api/src/lib.rs` (exports), `crates/engine/src/http/agents_workflow.rs` (preset cache +
projection, install job, remove synchronous npm runner), `crates/engine/src/http/mod.rs` (state),
`crates/engine/tests/agents_workflow.rs`, `crates/engine/tests/core.rs`,
`contract/v1/{VERSION,CHANGELOG.md,golden/*}` (revision 20 bless, combined with the library phase).

Shell/UI:
`apps/codedon/src-tauri/src/terminal/mod.rs` (restart + stored launch inputs),
`apps/codedon/src-tauri/src/commands/terminal.rs` (`terminal_start_daemon`),
`.../commands/{allowlist.rs,mod.rs}`, `.../capabilities/main.json`, `.../tests/bindings.rs`,
`apps/codedon/src/lib/terminal/session.ts` (side-list/notice/preset argv models),
`apps/codedon/src/lib/terminal/__tests__/session.test.ts`,
`apps/codedon/src/lib/agent/{workflow.ts,wire.ts}`,
`apps/codedon/src/lib/agent/__tests__/workflow.test.ts`,
`apps/codedon/src/lib/api/{commands.ts,transport.ts}`,
`apps/codedon/src/lib/api/__tests__/commandClient.test.ts`,
`apps/codedon/src/components/terminal/TerminalDock.tsx`,
`apps/codedon/src/components/agent/AgentPanel.tsx`,
`apps/codedon/src/components/__tests__/agentPanel.test.tsx`.

E2E/captures/docs:
`apps/codedon/e2e/{terminal.spec.ts,b8.8.agents.spec.ts,bridge.ts}`,
`docs/evidence/b8.2/ide-terminal-{launcher,side-tabs}.png`,
`docs/evidence/parity/ide-terminal-launcher.{png,aria.txt}`,
`docs/gaps-terminal.md` (this file), `docs/PARITY-GAPS.md`,
`docs/scaffold-b8.2-evidence.md`, `docs/scaffold-b8.8-evidence.md`.
