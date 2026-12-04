#import "lib.typ": *

#heading[Troubleshooting reference]

Diagnose from the outside in: *Does the app window work? → Does the engine answer? → Is the workspace
trusted? → Is the specific service installed/configured? → What does the typed error say?* Almost
every failure in codedon is reported with a code and a reason; the code is the fastest path to the
fix.

#heading(level: 2)[First-response flow]

1. *Look at the status bar.* If the engine is unavailable, no engine surface can work; go to
   Diagnostics.
2. *Open About/Diagnostics.* Copy diagnostics; check engine status, data path, log tail, doctor
   checks.
3. *Read the exact error.* A typed refusal names the missing/blocked thing (trust, adapter, server,
   permission, stale digest, conflict).
4. *Check the data/log path exists and is writable.* A read-only profile or full disk produces
   broad failures.
5. *Retry only after fixing the cause.* Retrying a stale apply or a failed auth usually reproduces it.

#heading(level: 2)[Engine and startup]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Window opens, engine unavailable], [supervisor failed / stale record], [Diagnostics; `codedond doctor`; data path permissions; remove stale `engine.json` only while no engine runs],
  [Engine exits 1 at startup], [bad data dir/migration/bind failure], [Read the log; restore the backup; free the port; do not delete the database blindly],
  [Engine exits 20], [another engine owns the data dir], [Use the running instance; `codedond status`; do not kill blindly],
  [Engine exits 3/4 from CLI], [not running / refused token], [Start from the app or `codedond serve`; ensure same data dir/token],
  [Engine restarts repeatedly], [crash/panic/port conflict], [Log tail, crash records, event log; report with CODEDON_LOG=debug],
  [Doctor exits 5], [failed check], [The check name/state tells you which path/token/port/contract failed],
)

#heading(level: 2)[Workspaces and files]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Read-only workspace], [workspace_not_trusted], [Trust the folder; verify the canonical path],
  [Save refused], [file_conflict / stale digest], [Cancel; merge; save again after the external change],
  [File is viewer-only], [large-file tier], [Use an external tool for huge files; the tier is deliberate],
  [Cannot open binary/encoded], [typed decode refusal], [Convert externally; do not force a wrong encoding],
  [Path refused], [outside root/.. /secret/VCS], [Use a path inside the trusted root; secret/VCS writes are blocked by policy],
  [Explorer empty], [watcher/root issue], [Refresh; check `/v1/watch`/diagnostics; permissions],
  [File changed externally], [conflict/watcher event], [Reload or merge; do not save over the external change blindly],
)

#heading(level: 2)[Terminal]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Daemon unavailable], [terminal_unavailable], [Fallback works; click Start daemon; check sidecar/runtime path],
  [No output], [fallback/pipes/agent TUI], [Check the tab backend banner; resize the pane; run a simple command],
  [Cannot reattach], [processes are gone], [Reopen with saved argv/cwd or Relaunch; daemon may have restarted],
  [Paste guard wrong], [single-line/no control chars], [Only multi-line/control pastes are guarded by design],
  [F1/function keys swallowed], [TUI terminfo], [Use the app's chord/terminal mapping; note the active TUI],
  [CLI session refused], [terminal_scope], [Do not pass another id from inside an injected session],
  [Fallback not controllable], [session-only env], [Start the daemon for full control],
)

#heading(level: 2)[Agents]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Preset missing], [detection/probe], [Refresh; install CLI; check PATH/PATHEXT; check version probe],
  [Agent never starts], [adapter/protocol], [Check terminal output; use terminal launch for non-ACP TUI],
  [No responses], [session/load/queue], [Check protocol mode, permissions/queue state; read adapter error],
  [Permission stuck], [waiting], [Answer the card; the engine will not auto-allow],
  [MCP tools missing], [wiring/path], [Check MCP tab/trust dialog; restart agent; verify codedon-mcp path],
  [Resume unavailable], [adapter no session/load], [Replay is intentionally refused; start a new session],
  [Seal refuses], [evidence missing], [Inspect step results; fix skipped/failed step or missing artifact],
)

#heading(level: 2)[Git and SCM]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Not a git repository], [no repo], [Open the repo root; Git surfaces are hidden/typed unavailable],
  [Stage stale], [stale base], [Refresh; re-select lines; the base changed],
  [Push auth failed], [git_auth_failed], [Configure Git credential helper/SSH agent; retry the job],
  [Push rejected/diverged], [non-fast-forward], [Fetch/pull/reconcile; no force push],
  [Merge Continue disabled], [conflicts remain], [Resolve/stage every file; count is shown],
  [Binary conflict], [binary refusal], [Keep our/their version; no decode],
  [Worktree remove refused], [current/main/locked/dirty], [Switch/clean; never forces],
  [Submodule init/update], [pin/unavailable], [Check `.gitmodules`, URL access and pin; safe checkout only],
)

#heading(level: 2)[Debug]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Adapter not found], [detect/install], [Settings → Adapters install; lldb-dap manual; check PATH],
  [Launch config skipped], [import validation], [Use supported type/placeholders/cwd; read skip reason],
  [Breakpoint unverified], [adapter rejection], [Check source mapping/line; generated/binary lines may not bind],
  [Attach fails], [pid/perms/arch], [Choose an accessible process; elevation is refused by design],
  [No variables], [not stopped/scope], [Pause at a stop; select a frame; check adapter support],
  [Run to cursor refused], [temp point unverified], [Choose a reachable line; no "continue and hope"],
)

#heading(level: 2)[Language servers and editor]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Server unavailable], [detect/probe], [Settings → Language servers detect/refresh; check PATH/version],
  [No diagnostics], [server/indexing/pull], [Wait for initialization; check server output; Problems filters],
  [Apply edit stale], [stale digest], [Re-run action/format; apply fresh plan],
  [Rename refused], [outside root/secret/VCS], [Edit scope is bounded; rename only workspace files],
  [Code lens read-only], [client/unknown command], [Only safe compiled commands execute; unknown is refusal],
  [Editor lag], [large file/extension], [Check tier/minimap/perf gate; close extra panes],
)

#heading(level: 2)[Receipts, library and Inspect]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Receipt unverified], [evidence/current recheck], [Read not-verified panel; re-check or complete evidence],
  [Signature untrusted], [key store], [Import/trust the signing key; verify identity out of band],
  [Library unconfigured], [no root], [Pick root/set CODEDON_LIBRARY_ROOT; validate generated files],
  [Copy refused], [licence evidence], [Read the licence note; NOASSERTION is refused],
  [Reposcrap refresh diverged], [non-FF], [Reconcile manually; dry-run writes nothing],
  [Inspect permission denied], [TCC/Accessibility], [Grant in System Settings; re-grant after re-sign],
  [Inspect action unverified], [slow app], [Wait/refresh; `effect_verified` is honest],
)

#heading(level: 2)[Install and build]

#table(
  columns: (1.5fr, 1.3fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 4pt,
  table.header([Symptom], [Likely code/state], [Fix]),
  [Installer blocked], [unsigned], [Verify SHA-256; use only a trusted artifact],
  [No window], [webview asset/CSP], [Build `dist`; check logs; reinstall if assets are stale],
  [Missing sidecar], [staging/runtime], [Rebuild sidecars via `tools/stage-sidecars.ps1`; reinstall],
  [macOS build fails], [no SDK/toolchain], [Build on macOS; install Xcode CLT; use release workflow],
  [Tauri config error], [merged config/plugin], [Use the documented config overlay; inspect the error path],
)

#heading(level: 2)[When to collect a bug report]

Include:

- app version/build commit, OS, install artifact hash;
- surface and action, exact error code/message, whether it is reproducible;
- `codedond doctor --json`, `/v1/engine` (no token), diagnostics copy;
- log tail with `CODEDON_LOG=debug`;
- for debug/LSP: adapter/server version, config (redacted), project type;
- for Git: the operation and the typed refusal, not the full environment with credentials.

Never include the engine token, agent credentials, private keys, or unredacted secret paths.
