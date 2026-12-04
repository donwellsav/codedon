#import "lib.typ": *

#heading[How codedon is put together]

codedon is two programs and a set of sidecars. Understanding that split explains almost every
behaviour in this manual: why the status bar can say "engine unavailable" while the window still
works, why the webview never asks for a file path, and why some actions are "typed refusals" instead
of dialogs with a Retry button.

#diagram("diagrams/architecture.svg", [The shell, the engine, the OS and the data root. Arrows are process and authority boundaries, not just data flow.])

#heading(level: 2)[The shell]

The shell is the Tauri process (`codedon.exe` on Windows, the `.app` bundle on macOS). It owns:

- the native window, menu bar, dialogs, notifications, clipboard, deep links and autostart;
- the engine supervisor: it finds or starts `codedond`, waits for its discovery record, holds the
  bearer token, and restarts it with backoff if it dies;
- the terminal host: it connects to `codedon-terminald`, fans output out to panes, runs the in-process
  PTY fallback, and stages sidecars into a content-addressed runtime directory;
- the typed command layer. The webview can call only the commands on the shell allowlist, and every
  command has a capability grant and a generated TypeScript contract.

The shell is the only layer allowed to touch OS handles or the engine token. The webview is treated as
untrusted: it cannot read the token, spawn a process, or open a path by itself.

#heading(level: 2)[The engine]

`codedond` is the local daemon. It binds a loopback HTTP server and an SSE stream, authenticates every
mutating request with the per-run bearer token, and owns:

- workspace registration, trust, the filesystem boundary and the watcher;
- SQLite storage, migrations, crash drafts and recovery;
- documents (encoding, EOL, save decisions, large-file tiers), Git, search/index, LSP, DAP;
- durable jobs and workflows, the staged workspace and its apply journal;
- agents/ACP, receipts/evidence, the library consumer, projects, scrapbooks and the terminal proxy;
- computer use on Windows (UI Automation) and macOS (Accessibility/ScreenCaptureKit).

The engine never accepts a command string. It starts processes from argv arrays through a guarded
runner, confines paths through the same path algebra used by the wire API, classifies secret-like
content before copy/write, and writes audit/evidence rows for privileged actions.

#heading(level: 2)[The sidecars]

| Sidecar | Role |
| --- | --- |
| `codedond` | the engine; also the operator CLI (`status`, `stop`, `doctor`, `terminal`) |
| `codedon-terminald` | durable terminal daemon: PTY sessions, reattach, raw recording |
| `codedon-terminal` | terminal operator CLI for recovery and scripts |
| `codedon-mcp` | MCP server over the engine's `/v1` routes (stdio and Streamable HTTP) |
| `codedon-crashmon` | out-of-process crash monitor for the shell; records stay local |

The shell copies the sidecars into `<mutable root>/runtime/<sha8>/` on first launch and executes those
copies. Upgrading replaces the installer's copies; a live daemon is attached to and drained rather
than killed. The MCP server is also copied to a stable `<root>/bin/codedon-mcp` path because agent
configuration files reference that path.

#heading(level: 2)[The wire contract]

The engine's API is a versioned contract under `contract/v1/`:

- `VERSION` names the contract, wire version, schema revision and digest.
- `golden/` contains one fixture per wire type and the route table.
- `CHANGELOG.md` records what changed at each schema revision.

The shell, MCP server and tests speak the same contract. The TypeScript bindings are generated from
the Rust types; the shell's capability file, command allowlist and generated command metadata must
agree. This is why a "missing command" is almost always a contract/bindings mismatch rather than a
UI bug.

#heading(level: 2)[Engine lifecycle]

#diagram("diagrams/lifecycle.svg", [Startup ordering and shutdown. The ready state is published only after migrations and recovery complete.])

The engine is single-instance per data directory. It acquires a lock before writing state, opens and
migrates SQLite, recovers crash drafts and interrupted work, reconciles stages, binds loopback, writes
`engine.json`, and only then reports ready. Shutdown is ordered: stop accepting, settle jobs, flush
write-behind and checkpoint, remove the marker, release the lock.

`codedond status` is a discovery read plus an unauthenticated health probe. `codedond stop` is an
authenticated HTTP shutdown. Neither uses pid signalling.

#heading(level: 2)[Trust, authority and evidence]

#diagram("diagrams/security.svg", [Authority narrows as you move from the renderer to the OS. Every crossing is a typed command or a checked engine operation.])

Three rules are worth remembering:

1. *Trust is per workspace and explicit.* An untrusted folder is readable for display but all
   mutations are refused. Trust is stored by the engine, not inferred from the path.
2. *The engine is the only authority for effects.* The UI may *ask* to save, stage, run or attach;
   the engine re-validates the path, trust, digest, secret classification and capability before it
   acts.
3. *Evidence is a first-class output.* Mutations that matter produce audit rows, receipts or both.
   A receipt's verdict is re-derived, not copied from the stored value.

#heading(level: 2)[What "the engine is unavailable" means]

If the shell cannot reach the engine, the window still renders. The status bar says so, the engine
panels show the reason and the diagnostics entry points, and the terminal can fall back to a real
in-process PTY. This is deliberate: a transport failure must not be disguised as an empty workspace
or a successful save.

#heading(level: 2)[Platform model]

| Platform | Window/runtime | Computer use | Terminal | Notes |
| --- | --- | --- | --- | --- |
| Windows 10/11 | Tauri 2 + WebView2 | UI Automation + GDI/PrintWindow + SendInput | `codedon-terminald` + fallback | primary built/tested platform |
| macOS | Tauri 2 + WKWebView | Accessibility + ScreenCaptureKit/CGWindowListCreateImage + CGEvent | `codedon-terminald` + fallback | code and CI matrix; no macOS hardware run in this build |

Both platforms use the same engine, contract and UI. OS-specific code is confined to the shell,
`codedon-computer`, `codedon-osverify` and the terminal host.

#note[
  The engine data directory is not the install directory. On Windows, the installer owns
  `%LOCALAPPDATA%\codedon`; mutable state lives in `%LOCALAPPDATA%\dev.codedon.desktop`. The two are
  deliberately separate so upgrades and uninstalls do not delete your workspaces, and so the app can
  write without administrator rights.
]
