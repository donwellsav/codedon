#import "lib.typ": *

#heading[Language intelligence and Problems]

codedon runs language servers as bounded child processes and exposes their features through the same
engine/UI model as the editor. The engine owns server processes, configuration and the edit-safety
gate; the webview only asks for results.

#shot("../evidence/b8.3-b8.6/ide-lsp-symbols.png", [Workspace symbol search over the language server, with server-side query and keyboard navigation.])

#heading(level: 2)[Server registry and detection]

The LSP client has a first-party Content-Length JSON-RPC framing (not a third-party client owning the
transport), a bounded server pool and per-OS detection:

- PATH/PATHEXT/known directories/npm `.cmd` shims;
- a short version probe with a timeout; a probe failure is reported, not treated as "not installed";
- a 60-second detection cache with an explicit Refresh;
- process-tree kill on crash/timeout and a frame-size cap.

Servers are per language and per workspace. A disabled server is stopped; a config change restarts
the affected servers and re-opens documents.

#heading(level: 2)[Configuration layers]

Settings → Language servers has two layers:

- *User* (`<root>/lsp.json`): enabled, path, args, env names, initialization options;
- *Workspace* (`<workspace>/.codedon/lsp.json`): overrides per field without erasing the user
  path/args/env.

Import accepts the settings envelope, a row array, or an old id-keyed config. Refused rows are listed
with reasons. Detect re-probes the installed servers. The engine watches both layers and reloads on
external edits (debounced); a disabled server is stopped.

#heading(level: 2)[Editor features]

The editor LSP bar and inline surfaces provide:

- *Hover* and *completion* (server completion, snippets where advertised);
- *Signature help* triggered by `(`/`,`/typing or `Ctrl+Shift+Space`, with overload cycling
  (`Alt+Up/Down`), active parameter and documentation;
- *Definition / references* and *document symbols*; a workspace symbol picker queries the server;
- *Formatting* through the edit-preview/apply gate;
- *Code actions* at the current selection (not a collapsed cursor);
- *Rename* with a preview plan and explicit apply;
- *Inlay hints* (display, plus Accept when the server provides `textEdits`);
- *Semantic tokens* (full/delta/range where advertised) with the current token palette;
- *Code lenses* with resolve and safe command execution.

#shot("../evidence/gaps-lsp-remaining/ide-lsp-code-lens.png", [Code lenses for references and runnable test/debug actions, with the action class/confirmation.])

#shot("../evidence/gaps-lsp-remaining/ide-lsp-signature-help.png", [Signature help with active parameter and overload navigation.])

#heading(level: 2)[Code lenses and commands]

Rust analyzer returns reference lenses and runnables. Lens actions are classified:

- *Run Test / Run / Bench*: converted to a shell-free allow-listed `cargo` argv, shown in a
  confirmation dialog, then run as a durable `lsp_runnable` job;
- *Debug*: a cargo build (`--no-run --message-format=json`) is run, the single executable artifact
  is resolved, a Rust debug adapter is selected and a DAP session starts. No adapter means a typed
  refusal.
- *Update Tests*: the runnable's snapshot env (`UPDATE_EXPECT`, `INSTA_UPDATE`, `SNAPSHOTS`) is
  retained and the run becomes a durable `lsp_update_test` job after confirmation.
- Unknown/client-only commands remain read-only; a server command is never forwarded silently. The
  command result is previewed before any edit is applied.

#heading(level: 2)[Diagnostics and Problems]

Diagnostics arrive as push (`publishDiagnostics`) and pull (`textDocument/diagnostic`) where the
server advertises it. The engine keeps document versions/result ids, merges push+pull per document,
dedupes by exact position/message and drops stale generations. The editor gutter and Problems panel
show the same set:

- source (cargo check, LSP, etc.), severity, code, path:line:column and message;
- filters by source/severity; click opens the editor at the position;
- a check run and an LSP diagnostic with the same identity are merged, not duplicated.

#shot("../evidence/parity/ide-panel-problems.png", [Problems: check and language-server diagnostics with source/severity filters and counts.])

#heading(level: 2)[Edit safety]

Every server edit (format, code action, rename, inlay-hint edit) goes through a plan:

- the plan records file/range/text edits and a base SHA-256 per file;
- the engine refuses outside-root, VCS, secret and oversized paths;
- apply is atomic per file with rollback; a file that changed since the plan is stale and refused;
- the UI previews the plan and applies only on confirmation.

This is why a language server cannot silently overwrite a file. It is also why a stale plan is a
typed refusal rather than a best-effort write.

#heading(level: 2)[Language-server troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Server not detected], [Check the command/version probe, PATH/PATHEXT and Settings → Language servers. Use Detect/Refresh.],
  [No completion/hover], [The server may be disabled, still indexing, or not support the method. Check the server status/output.],
  [Code lens is read-only], [The server command is unknown/client-side or not safely executable; that is a typed refusal, not a dead button.],
  [Edit apply refused stale], [The file changed after the plan; re-run the action and apply the fresh plan.],
  [Semantic colors limited], [The current palette is the shipped class set; unsupported token types are intentionally not invented.],
  [Workspace symbols empty], [No project/workspace loaded by the server; open a document and let the server initialize.],
)
