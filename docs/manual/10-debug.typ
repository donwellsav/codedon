#import "lib.typ": *

#heading[Debugging]

The debugger is a DAP client in the engine plus a dock surface in the shell. It spawns real adapters,
speaks the Debug Adapter Protocol over stdio or loopback TCP, and keeps the engine as the authority for
sessions, breakpoints and source facts.

#shot("../evidence/parity/ide-debug.png", [Debug dock: session controls, stack, scopes/variables, watches, breakpoints, exception filters and console.])

#heading(level: 2)[Launch configurations]

The Debug dock has Launch and Attach tabs. Launch configurations can come from:

- detected adapter defaults (for example a Python file or a Rust binary);
- `.vscode/launch.json` imported from the workspace;
- `.codedon/launch.json` imported/overridden by the project;
- a manual configuration edited in the dock.

Imported configs are validated with the same validator as a stored configuration. Unsupported vendor
types, `${file}`, `${env:…}` placeholders, outside-workspace `cwd`, compounds and other unsupported
shapes are reported as skipped with reasons; nothing is executed speculatively. A launch config names
the adapter, request, program/module, args, cwd and environment.

#heading(level: 2)[Sessions]

A session moves through created → initializing → running/stopped → terminated, with failed states
reported explicitly. The engine:

- resolves the adapter from the registry/installed adapters;
- confines cwd/program to the trusted workspace where the adapter requires it;
- checks the workspace trust before spawning;
- records the session, adapter, program and state;
- relays events (stopped, output, terminated) and stdout/stderr to the dock.

Restart re-sends the launch configuration. Attach attaches to a process (pid) and does not launch a
new program. Closing a session is explicit; the engine does not silently kill a debuggee.

#heading(level: 2)[Attach]

The Attach tab lists host processes from a bounded platform probe (name/pid/arch where available),
with a filter and Refresh. Select a process and *Attach to selected process*. The pid is written
under the adapter's spelling (`processId` for debugpy/dlv/netcoredbg, `pid` for lldb-dap/codelldb).
Protected/unknown processes may have no architecture or executable path; the UI says so rather than
inventing them. An inaccessible pid is the adapter's own refusal, shown verbatim.

#heading(level: 2)[Breakpoints]

- Click the gutter to toggle a line breakpoint; use the table for a list.
- A breakpoint can have a condition, hit count and log message where the adapter supports it.
- Function breakpoints are a separate table and whole-set replace.
- Exception filters are adapter-advertised; per-filter conditions are supported and remembered per
  workspace in `debug.json`.
- The Source pane can also set/remove a breakpoint on the selected line and edit its condition/hit
  count/log message. No source file is written; only the breakpoint configuration is persisted.

Breakpoints are verified by the adapter. The marker shows verified/unverified/disabled/stale; a
request that fails is not painted as verified.

#heading(level: 2)[Stack, variables and console]

The stack shows threads/frames; selecting a frame loads scopes and variables. Variables can be
expanded lazily, paginated and filtered. `setVariable` is available where the adapter advertises it;
the engine fences the value to the current stop generation, so a late edit cannot apply to a new stop.

Watches are expressions evaluated at the current frame. The Debug console supports evaluation,
history (Up/Down) and adapter log/output frames; a logpoint hit appears as output without stopping.

#heading(level: 2)[Source and inline values]

The Source pane shows the selected frame's source read-only:

- workspace files via the normal file read path, with a stopped-line highlight;
- adapter source references via the DAP source route;
- outside-root absolute paths are shown but never opened;
- large files are bounded and truncated with a reason.

Inline values are adapter-provided (DAP `inlineValues`) and rendered as chips beside the stopped line.
If the adapter returns none, none are shown; the engine does not infer values.

#heading(level: 2)[Run to cursor]

`Ctrl+F10` or the pane button sets a temporary source breakpoint, verifies it with the adapter,
continues, and removes the point at the next real stop. If the adapter cannot verify the point, the
operation is refused typed and the session remains paused; there is no "continue and hope" fallback.
The outcome is announced in the console (actual stop, stop that happened first, or program ended).

#heading(level: 2)[Debug adapters]

Settings → Adapters installs pinned, digest-verified adapters:

| Adapter | Languages | Install |
| --- | --- | --- |
| CodeLLDB 1.12.3 | Rust/C/C++ | standalone VSIX from a pinned URL, SHA-256 verified |
| debugpy 1.8.22 | Python | pinned wheel via `pip --target` |
| dlv 1.27.2 | Go | tarball, SHA-256 verified |
| netcoredbg 3.2.0 | .NET | tarball, SHA-256 verified |
| lldb-dap | LLVM | detect-only; upstream provides no standalone macOS artifact |

The installer is a durable job with progress/log/cancel/retry. It never bundles an adapter into the
installer; a missing adapter is a typed refusal. Real adapter sessions are validated opt-in: Rust
(CodeLLDB), Python (debugpy), .NET (netcoredbg) and an attach case.

#heading(level: 2)[Debugging troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [No adapter found], [Settings → Adapters install/locate the adapter; check `adapter diagnostics`/detection; lldb-dap is manual.],
  [Launch config skipped], [Read the import report: unsupported type/placeholder/compound/outside cwd. Edit a manual config or the project file.],
  [Breakpoint unverified], [The adapter did not accept the path/line; check source mapping, generated code and the adapter output.],
  [Attach fails], [Check pid access, architecture and the adapter's attach policy; protected processes cannot be attached.],
  [Variables show stale], [The stop generation advanced; refresh the stack or evaluate at the current stop.],
  [Run to cursor refused], [The adapter could not verify the temporary breakpoint; choose a reachable, executable line.],
  [Program exits immediately], [Check console/launch args/cwd, and whether the adapter needs a build step; Debug lenses build cargo artifacts first.],
)
