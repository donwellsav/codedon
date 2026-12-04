# codedon user manual

This is the user manual for the codedon desktop app. It covers installation, the window, every
activity, common workflows, keyboard shortcuts, files on disk, and troubleshooting. For architecture
and contribution work see [`DEVELOPER.md`](DEVELOPER.md).

---

## 1. Install and launch

### Windows

Install one of the artifacts built from this repository:

- `codedon_0.1.0_x64-setup.exe` (NSIS, per-user)
- `codedon_0.1.0_x64_en-US.msi` (per-machine MSI)

The current artifacts are **unsigned**, so SmartScreen may warn. The NSIS installer supports a
"delete app data" uninstall option; uninstalling normally keeps your workspaces and history.

### macOS

The app and DMG are built on a macOS host (see [`build-installers.md`](build-installers.md)). The
current Windows build host cannot produce a macOS binary. On macOS, grant Accessibility and Screen
Recording only if you want to use **Inspect** (computer use); the app works without them.

### First launch

1. The shell starts the engine (`codedond`) on loopback and shows the Home activity.
2. **Open folder** registers a workspace. A dialog asks you to trust it; trust is required before
   file writes, terminals, Git mutations, tools, or agents can operate there.
3. Pick a recent workspace or open a folder from the Explorer. The Home screen also offers
   **Start from the library** and **Clone repository** when those services are configured.

### Where your data lives

| Data | Windows | macOS |
| --- | --- | --- |
| Mutable root | `%LOCALAPPDATA%\dev.codedon.desktop` | `~/Library/Application Support/dev.codedon.desktop` |
| Engine data | `<root>\data` | `<root>/data` |
| Settings/keymap | `<root>\settings.json`, `<root>\keymap.json` | same under the root |
| Shell logs | `<root>\logs` | `<root>/logs` |
| Engine staged binaries | `<root>\runtime\<sha8>` | same |
| Install tree (NSIS) | `%LOCALAPPDATA%\codedon` | app bundle |

`CODEDON_DATA_DIR` overrides the engine data directory; `CODEDON_APP_DATA_DIR` overrides the mutable
root. The install tree is never used for mutable state.

---

## 2. The window

```text
┌ activity bar ┬ sidebar ─────────────┬ editor tabs ────────────────────────┐
│ Home         │ Explorer / Search /   │ breadcrumbs / editor                │
│ Explorer     │ SCM / Agents /        │                                     │
│ Search       │ Library / Projects /  │                                     │
│ ...          │ Receipts / Jobs / ... │                                     │
│              ├───────────────────────┴─────────────────────────────────────┤
│              │ bottom dock: Terminal / Problems / Output / Debug / Tasks   │
└──────────────┴──────────────────────────────────────────────────────────────┘
 status: engine · problems · cursor · language · encoding/EOL · branch · workspaces
```

- **Activity bar** switches the sidebar. Tooltips show the default shortcut.
- **Sidebar** is resizable (drag the splitter or use the separator's arrow keys).
- **Editor** holds tabs and up to two panes; tabs can be closed, pinned, copied, or split through
  the tab menu.
- **Bottom dock** holds Terminal, Problems, Output, Debug, Tasks, Tools. Its splitter is draggable
  and keyboard-adjustable.
- **Status bar** shows engine connection, problems, cursor position, language, encoding/EOL, branch,
  workspaces and theme. The branch item opens a branch menu.

The shell supports a **compact density** setting and remembers sidebar/dock sizes.

---

## 3. Workspaces

- **Open folder** registers the directory and asks for trust. Untrusted workspaces are read-only.
- **Recent workspaces** appear on Home and in the command palette.
- **Close workspace** removes it from the session; it does not delete files.
- **Trust** can be granted later from the workspace prompt or About/Diagnostics.
- The engine resolves paths with a confined path algebra; `..`, absolute escapes, symlink escapes,
  VCS internals and secret-like files are refused at the engine boundary.

---

## 4. Commands, quick open and search

- **Command palette** (`Mod+Shift+P`, or `F1`): every command, filtered and keyboard-runnable.
- **Unified palette** (`Mod+K`): commands, files and symbols in one list.
- **Quick open**: start typing in the palette with no `>` prefix for recent and workspace files.
- **MRU tab switcher** (`Ctrl+Tab` / `Ctrl+Shift+Tab`): cycles open tabs in use order.
- **Search activity** (`Mod+Shift+F` or the activity bar):
  - **Content**: FTS5 terms/phrase with include/exclude globs, case control, context lines.
  - **Regex**: bounded real-file scan (reported as `truncated` when the budget is hit); not the index.
  - **Symbols**: index-backed symbol search.
  - **Files**: path search.
  - Replace: preview and apply in one file, or replace across files with dry-run first.
- Search results open at the exact line/column. The session p95 is shown in the sidebar.

---

## 5. Editor

### Opening and saving

- Open files from Explorer, quick open, search results, Problems, outline, or SCM.
- Save with `Mod+S`. The engine detects encoding/BOM/EOL, preserves edits as UTF-8 text, and reports
  save conflicts when the file changed on disk.
- The save/conflict dialog offers **Cancel** (writes nothing) and **Merge** (structured regions you
  apply explicitly). Nothing is force-written.

### Editing

- CodeMirror 6 provides syntax highlighting, bracket matching, multi-cursor, undo/redo, IME support,
  find, folding, and large-file tiers.
- **Breadcrumbs** show the symbol path; the **outline** lists document symbols; click to jump.
- **Minimap** is on by default for normal documents (`Mod+Alt+N` toggles it). Very large documents
  disable it with a stated reason.
- **Tabs**: close (`Ctrl+F4`), split right/down from the tab menu, pin, copy path, reveal in Explorer.
- **Splits** keep independent tab strips and persist across restarts.
- **LSP bar**: hover, definition, references, format, code actions, rename preview/apply, code lenses,
  signature help and inlay hints when a language server is available.
- **Code lenses**: Run Test, Debug, Update Tests and reference lenses show actions. Debug builds the
  cargo artifact and starts a DAP session; Update Tests runs as a durable job with snapshot-update
  env (e.g. `UPDATE_EXPECT`). Unknown commands stay read-only.
- **Minimap**: overview of the document with a viewport box; click to jump, drag to select.

### Keyboard editing

The default keymap is a full 57-binding set; `Settings → Keys` shows every command and lets you
rebind, reset, inspect conflicts, import and export. Common defaults:

| Action | Shortcut |
| --- | --- |
| Command palette | `Mod+Shift+P` |
| Unified palette | `Mod+K` |
| Save | `Mod+S` |
| Quick open | type in the palette |
| Search activity | `Mod+Shift+F` |
| Toggle sidebar | `Mod+B` |
| Focus sidebar | `Mod+0` |
| Next/previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Close tab | `Ctrl+F4` or `Mod+Alt+W` |
| Terminal dock | `Ctrl+J` / `Mod+Shift+J` |
| Debug dock | `Mod+Shift+D` |
| Problems | `F8` (editor) / `Mod+Shift+M` |
| Minimap | `Mod+Alt+N` |
| Settings | `Mod+,` |

`Mod` is `Ctrl` on Windows and `Cmd` on macOS.

---

## 6. Terminal

The terminal is a real PTY, not a fake console.

- **Terminal dock** (`Ctrl+J`): tabs, splits, search, transcript download, paste guard, shell/agent
  launcher.
- **Launcher**: default shell, detected agents (Claude Code, Codex, opencode, Gemini, etc.), recent
  sessions, custom argv. Agent rows use the engine's exact argv; Claude Code gets the documented
  `--mcp-config` only when the project `.mcp.json` is wired.
- **Durable daemon**: `codedon-terminald` owns sessions and can reattach them across shell/app
  restarts. **Restore** offers Reattach/Reopen/Resume/Relaunch or Skip and explains when processes are
  gone.
- **Fallback**: if the daemon is unavailable, a real in-process PTY opens with a "not durable" banner
  and a one-click "Start daemon". A journal preserves bounded scrollback so a restart can show a
  read-only transcript and a fresh Reopen.
- **Paste guard**: multi-line or control-character pastes open a modal showing the tab/session, line
  count, numbered lines and visible control pictures. Cancel is focused; Send writes exact bytes.
- **Agent tabs** show a status word/dot (`working`, `attention`, `exited`, etc.), the AGENTS strip and
  a deduped attention notice. `Collect receipt…` creates a draft from an exited agent.
- **Attention** is a labelled heuristic (OSC 9/777/99, BEL, prompts, nonzero exit); it never overrides
  a certain `exited` state.

### Terminal control environment

Sessions receive:

```text
CODEDON_TERMINAL_SESSION    the session id
CODEDON_TERMINAL_SOCKET     daemon socket/endpoint
CODEDON_TERMINAL_TOKEN      daemon token (child env only; never shown/logged)
CODEDON_TERMINAL_CLI        the codedond binary to use
CODEDON_WORKSPACE           the workspace tag
```

Fallback sessions get the session id/workspace only (no daemon control). An agent can then run:

```text
codedond terminal status
codedond terminal list --json
codedond terminal read <id>
codedond terminal send <id> --text "cargo test"
codedond terminal wait <id> --for exit --timeout 300
codedond terminal transcript <id> --out transcript.txt
```

Exit codes: 0 observed, 1 fatal, 2 usage, 3 no daemon/session or engine, 4 refused/timeout.

---

## 7. Source control

The SCM activity has tabs: **Changes / Merge / History / Blame / Remote / Tags / Worktrees /
Submodules**.

### Changes

- Status/diff for the workspace, staged and unstaged groups.
- **Hunk actions**: Stage/Unstage/Discard.
- **Per-line actions**: select added/removed lines (Space, Shift+click range), then Stage/Unstage/
  Discard selected. A confirmation is shown for discard.
- **Commit** box with message; branch control; refresh.

### Merge

When a merge/rebase/cherry-pick/`git am` is in progress:

- Conflicted files list with status and reason.
- Three panes: Base / Ours / Theirs.
- Per-region **Accept ours / theirs / both / base**, Keep markers, or edit the resolution.
- **Save and mark resolved** writes through the file-save path and stages.
- **Continue** refuses while conflicts remain; **Abort** is gated on the actual operation.
- Binary conflicts show size/digest and **Keep our/their version**; delete/modify and add/delete can
  keep the present side or delete; symlinks keep target text; submodule gitlinks resolve index-only.

### History / Blame / Remote

- **History**: lane graph, commit detail, changed files, read-only file at commit, paging.
- **Blame**: per-line author/time/commit for the open file; click for commit detail.
- **Remote**: remotes, upstream/ahead/behind; fetch/pull/push as durable jobs with log, cancel/retry,
  typed auth/divergence refusals; branch create/rename/delete/upstream.

### Tags / Worktrees / Submodules

- Tags: local list, remote view, create lightweight/annotated, local delete.
- Worktrees: list/add/remove/prune under a confined engine root.
- Submodules: status/init/update/sync at pinned commits (safe checkout; never forced).

The status bar's branch item opens the same switch/create menu.

---

## 8. Debug

- **Debug dock** (`Mod+Shift+D`): Launch/Attach tabs, session controls, call stack, scopes, variables,
  watches, console, breakpoints, exception filters, function breakpoints, inline values.
- **Launch configurations**: detected configs plus imports from `.vscode/launch.json` and
  `.codedon/launch.json`. Unsupported placeholders/compounds are skipped with reasons.
- **Breakpoints**: click the gutter, use the table, or edit in the Source pane; conditions, hit counts
  and log messages are supported where the adapter advertises them.
- **Run to cursor** (`Ctrl+F10` or pane button): sets a temporary verified breakpoint, continues, and
  removes it at the next real stop; refuses typed when the adapter cannot verify.
- **Attach**: browse host processes, filter, pick one and attach with the adapter's spelling.
- **Source pane**: shows the selected frame's source with the stopped line; click path to open it.
- **Adapters**: Settings → Adapters installs pinned CodeLLDB, debugpy, dlv and netcoredbg with digest
  verification. `lldb-dap` is detect-only (upstream ships no standalone macOS artifact); the UI shows
  manual instructions.

---

## 9. Problems and language servers

- **Problems** merges cargo-check diagnostics and LSP diagnostics with source/severity filters and
  click-to-line.
- **Settings → Language servers** enables/disables servers, edits path/args/env/init options, chooses
  user vs workspace layer (`<workspace>/.codedon/lsp.json`), detects and imports old configs.
- Supported surfaces: hover, completion, signature help (server triggers), definition, references,
  document symbols, formatting, code actions at selection, rename preview/apply, inlay hints,
  semantic tokens (full/delta/range), pull diagnostics, workspace symbols, code lenses.
- Real rust-analyzer and TypeScript language server runs are the validation target; the fake LSP
  server drives the deterministic matrix.

---

## 10. Agents

- **Agents activity** has Chat / Review / Changes:
  - **Chat**: transcript with messages, thought/tool/plan cards, permission cards, queue strip,
    sandbox tier banner, MCP status.
  - **Review**: reference summary, attribution, per-hunk Accept/Revert (recorded engine calls).
  - **Changes**: launch presets, MCP wiring trust dialog, history Resume/Replay, adapter install,
    receipt draft.
- **Launch**: presets are detected from PATH and cached for 60 seconds (Refresh bypasses); argv is
  verbatim, with the documented Claude `--mcp-config` injection when the project MCP file is wired.
- **Permissions**: modal cards (Allow / Allow always / Deny / Esc); every decision is audited.
- **Queue**: edit/reorder/retry/remove/clear prompts before or while a turn runs.
- **History/resume**: sessions survive engine restarts; resume uses the adapter's `session/load` when
  advertised, replay is honestly refused when not stored.
- **Adapter installs**: durable jobs with progress/log/cancel/retry using pinned npm arrays.
- **Receipt bridge**: a draft is created from an exited agent tab; review and seal it in Receipts.

---

## 11. Library, projects and scrapbooks

### Library

Library is a read-only consumer of a generated scrap library. Configure its root with
`CODEDON_LIBRARY_ROOT` or the folder picker. It provides:

- catalogue search/facets/rank; record detail with identity, evidence, context and **Snippets**;
- **Use in project** (scaffold or vendor) through the project routes;
- extras indexes (wiki, workflows, corpora, tools, dependencies, app-docs, languages);
- context packs, licence bundles, deterministic Markdown/HTML/PDF report;
- the **Scrapbooks / Repositories** surface with native repo add/scan/extract/refresh/search/context/
  report and a persistent per-book index.

### Projects

Projects list records and detail with Build/Rebuild/Update/Test/Delete, status and artifacts,
licence bundles. Builds and clones are durable jobs; project Test runs the cargo test check in the
project directory and links to Jobs/Problems.

Clones and Repositories manage Git clones under the data root; Scrapbooks are native catalogues.

---

## 12. Jobs, workflows and changes

- **Jobs** lists durable jobs with phases, progress, bounded logs, cancel/retry, interrupted state.
- **Workflows** run JSON `workflow/2` DAGs: command/tool/check/route/notify/gate steps, durable gates,
  resume and a receipt. Run timeline shows real step results and evidence citations.
- **Changes** is the staged sandbox: diff/apply/probe/discard. Apply is all-or-nothing with a durable
  journal; a crashed apply is reconciled (roll forward/back) on restart and reported honestly.
- **Tools/Tasks** list and run the available tool catalog, including format conversion and recipes;
  unavailable tools state why.

---

## 13. Receipts

- **Receipts** lists receipts and their derived verdicts: verified, unverified, failed/contradicted.
- Detail shows evidence, checks, claims, limitations, signatures and SVR.
- Actions: create/collect/attach/sign/verify/re-check/export; keys can be generated and trusted.
- Receipts can be attached to Git notes (`refs/notes/receipts`) and verified independently.
- A workflow can auto-collect its own executed steps as evidence: command/tool/check are T2 (engine
  spawned argv, captured log/artifact digests), route/notify are T3 (product-mediated).

---

## 14. Inspect (computer use)

The Inspect activity lists desktop windows, shows a screenshot with a bounds overlay, an
accessibility tree, semantic actions, wait conditions, and an action log.

Safety tiers:

- **T0** read-only: windows, tree, screenshot, audit.
- **T1** semantic: Invoke/Toggle/SetValue/Select/Expand/Collapse/Scroll on advertised patterns.
- **T2** raw text/keys: requires per-call consent, a foreground target and a closed key vocabulary.

Password-manager and elevated targets are refused; system shortcuts are blocked; the driver never
steals focus. macOS additionally needs Accessibility and Screen Recording grants (System Settings
links are shown in typed errors). Every action is recorded in the audit log.

---

## 15. Settings and help

- **Settings** (`Mod+,`): Appearance, Editor, Files, Terminal, Language servers, Adapters, Keys,
  Update, About/Doctor. Rows are schema-backed and searchable; user/workspace scope where supported.
- **Keys**: every command grouped by category, current chord and context, search, recorder,
  conflict inspector, import/export.
- **Help**: offline topic catalog (keyboard, terminal, agents, receipts, library, projects, search,
  debug, computer); searchable.
- **About/Doctor**: build/commit, engine/data paths, limits, doctor checks, copy diagnostics, reveal
  logs, crash records, update state.
- **Updates** are unconfigured/unsigned in this build; the UI says so instead of pretending.

---

## 16. Command-line tools

`codedond` (shipped sidecar) supports:

```text
codedond [--data-dir PATH] [serve]     run the engine (default)
codedond status [--json]               is an engine running?
codedond stop [--wait SECONDS]         authenticated shutdown
codedond doctor [--json]               installation checks
codedond terminal <verb>               terminal control (see §6)
```

Exit codes: 0 success, 1 fatal, 3 not running/no session, 4 refused/timeout, 5 doctor failure,
20 another engine owns the data directory.

`codedon-terminald` and `codedon-terminal` are also shipped for direct operator/recovery use.

---

## 17. Recovery and backups

- Engine data is under `<root>/data`: SQLite, receipts, sessions, drafts, backups, logs.
- Crash drafts are recovered at startup; the shell writes crash records locally and never uploads
  them.
- Stage apply has a journal; interrupted applies are reconciled on startup. If an operator action is
  required, the stage is marked `stale` with the reason.
- Uninstalling normally keeps data. Back up the mutable root before a destructive reset.

---

## 18. Troubleshooting

| Symptom | What to check |
| --- | --- |
| Engine shows failed/restarting | About/Diagnostics: engine path, data dir, log tail; run `codedond doctor`; `codedond status` |
| Workspace is read-only | Trust the workspace (prompt or diagnostics) |
| Terminal says daemon unavailable | Fallback still works; click Start daemon; check `codedon-terminald` path in diagnostics |
| Agent cannot start | Check preset detection/Refresh, adapter install state, MCP wiring, and the sandbox banner |
| Debug adapter missing | Settings → Adapters install CodeLLDB/debugpy/dlv/netcoredbg; `lldb-dap` is manual |
| Save conflict | Choose Cancel or Merge; inspect the external change before applying |
| Git push/fetch fails | The job log shows auth/divergence/refusal; credentials come from Git's own helper/SSH agent |
| Inspect refuses | Grant Accessibility/Screen Recording on macOS; elevated/password-manager targets are refused by design |
| UI shows no shell | You are running the web UI without Tauri (`pnpm dev`); use `pnpm tauri dev` or the installed app |

Logs and diagnostics: **About → Copy diagnostics** and **Reveal logs**. Never paste the engine token
into a public issue.

---

## 19. Current limitations

These are recorded, not hidden:

- Installers are unsigned; no signed update feed or notarized macOS build exists.
- macOS has not been run here; use the macOS CI build path and manual smoke.
- Real WebView2/WKWebView automation and real screen-reader runs are not executed here; Chromium/WebKit
  Playwright are the proxies.
- Terminal fallback sessions are not durable and have no exact attention state; the daemon is the
  durable path.
- `lldb-dap` auto-install is impossible upstream; it is detect-only.
- The per-session terminal token ACL still needs a terminald protocol patch; the token is
  per-daemon-start with session pinning/OS-user isolation.
- Very large merge sides and some exotic Git conflict states are typed refusals rather than editors.
- macOS computer-use runtime requires TCC grants and a signed candidate for repeatable testing.

See [`PARITY-GAPS.md`](PARITY-GAPS.md) and the per-area `gaps-*.md` files for the detailed ledger.
