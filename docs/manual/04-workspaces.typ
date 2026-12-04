#import "lib.typ": *

#heading[Workspaces and trust]

A *workspace* is a folder registered with the engine and explicitly trusted. The engine does not
infer trust from location, ownership or a previous session. Opening a folder and granting trust are
two separate steps.

#heading(level: 2)[Opening a folder]

Use one of:

- *Home → Open folder*;
- *Explorer → Open folder*;
- *command palette → Workspace: Open Folder*;
- a recent workspace on Home;
- *Clone repository* on Home when the clone/project services are configured.

The directory is canonicalised and de-duplicated. If it is already registered, the existing record is
reused. The engine refuses a path that is a network share or an unresolvable root where the platform
rules require a local filesystem.

#heading(level: 2)[Trust]

The first open shows a trust prompt. Read it; the prompt names the folder and explains what trust
enables. Until trusted:

- files can be read and displayed;
- edits, saves, Git mutations, terminals, tools, agents and project builds are refused;
- the refusal is a typed error in the relevant surface, not a silent no-op.

You can grant trust later from the workspace prompt or About/Diagnostics. Trust is stored by the
engine in SQLite and survives restarts for the same canonical path. A folder moved or replaced is a
different path and must be trusted again.

#warn[
  Trust is an authority decision, not a sandbox. A trusted workspace can execute project commands,
  run build scripts through checks/tests, launch agents and write files. Only trust folders whose
  contents you are willing to run.
]

#heading(level: 2)[Recent workspaces and session restore]

Home lists recent workspaces with their last activity. Selecting one opens it, restoring the tab set
where possible. The session record is separate from trust: restoring a workspace never grants trust
silently.

#shot("../evidence/b8.11/ide-start.png", [Home/Start with a workspace, receipts strip, library starter cards and the open-folder action.])

#shot("../evidence/b8.11/ide-start-dialog.png", [The Start flow dialog: choose a library pick, scaffold or vendor, then open the new workspace.])

#heading(level: 2)[Path rules]

The engine resolves every path through `codedon_model`'s path algebra. In practice:

- workspace-relative paths cannot contain `..` escapes, absolute prefixes, drive prefixes or NUL;
- symlinks and junctions are checked after canonicalisation, so a link cannot escape the trusted
  root;
- VCS internals (`.git` and friends) are refused for ordinary file operations;
- secret-like files are classified before copy/write and may be refused with a reason;
- case handling follows the host filesystem; Windows paths are compared case-insensitively where the
  engine's path type says so.

These rules are why an operation that works in a terminal may be refused in the app: the app is
enforcing the workspace boundary.

#heading(level: 2)[The watcher]

The engine watches trusted roots with the platform watcher (ReadDirectoryChangesW on Windows, FSEvents
on macOS). It publishes `file.changed`/Git change events and updates the explorer/search results. In
the app:

- external edits appear in the tree and notify open documents;
- a save conflict is raised if the buffer changed externally;
- Git status refreshes on `git.changed`;
- the watcher state appears in `/v1/watch` and diagnostics if it cannot start.

The watcher is not a substitute for a build system. A generated file that changes outside the root by
a mount/junction may not be observed; the engine reports what it can observe.

#heading(level: 2)[Closing and removing]

- *Close workspace* ends the session and detaches the watcher; it does not delete anything.
- *Remove from recent* removes only the recent entry.
- *Delete project* (Projects activity) deletes the project record/artifact, not your source folder.
- Deleting a workspace from the engine's registry is a separate operation; the UI confirms it.

#heading(level: 2)[Workspace-scoped configuration]

Two configuration files can be workspace-scoped:

- `<workspace>/.codedon/lsp.json` for language servers;
- the user settings layer where a setting declares `userandworkspace`.

The LSP layer is loaded by the engine and watched; external edits restart the affected servers.
Workspace settings never override trust or security policy.

#heading(level: 2)[Multiple workspaces]

The engine supports multiple registered workspaces and shows the count in the status bar. The active
workspace scopes the explorer, search, SCM, debug, project and library actions. Some engine routes
require an explicit workspace id or root; the UI supplies the active one. There is no tenancy model
beyond the local OS user; this is a single-user desktop application.

#heading(level: 2)[Workspace troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Edits are refused], [Trust the workspace; check the exact error code in the toast/diagnostics.],
  [Folder opens empty], [It may be an unreadable/empty root; check the engine log and the folder permission.],
  [External file changes do not appear], [Refresh the explorer or check watcher state in `/v1/watch`/diagnostics; a network mount may be outside watcher support.],
  [Recent workspace is gone], [The mutable root may have been reset/backed up; reopen the folder and trust it again.],
  [A symlinked subfolder is not editable], [The canonical path escapes the trusted root; open the real folder or keep the link inside the root.],
)
