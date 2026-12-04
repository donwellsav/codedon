#import "lib.typ": *

#heading[Terminal and terminal agents]

codedon's terminal is a real PTY rendered by xterm.js. It is not a command runner with captured
output: keystrokes, resize, colors, alternate screen, exit codes and signals behave like a terminal.

There are two backends: the durable daemon and the in-process fallback.

#diagram("diagrams/terminal.svg", [Terminal data path. The daemon is the durable path; the fallback keeps a real shell available and is honest about its limits.])

#heading(level: 2)[The durable daemon]

`codedon-terminald` owns PTY sessions and a bounded raw recording. The shell connects over an
authenticated local socket, subscribes to a session, and fans output to the pane(s). Because the
daemon outlives the window:

- closing/restoring the shell can reattach to a live session;
- a restored session shows its scrollback and fresh prompt;
- a session whose process ended is reported as gone, with Reopen/Relaunch choices;
- the daemon keeps a session after the last pane detaches until the last subscriber leaves.

The engine's `/v1/terminal/*` routes proxy the same control API for MCP and agent tools; the shell
does not have a second terminal implementation.

#shot("../evidence/b8.2/ide-terminal-live.png", [A live daemon-backed terminal with the shell prompt and the terminal tab strip.])

#heading(level: 2)[The in-process fallback]

If no daemon resolves, or a daemon dies before a session is created, the shell starts a real PTY in
its own process:

- the same PTY/grid stack as the daemon;
- argv-verbatim or platform shell, cwd/env/workspace;
- a "not durable" banner with the exact reason and a one-click *Start daemon*;
- a fallback journal (bounded transcript + lifecycle record) so a restart can show read-only
  scrollback and a fresh Reopen;
- no cross-restart process reattach and no daemon control channel; the UI says so.

A live fallback tab can be promoted: *Relaunch in daemon* creates a new daemon session with the
same argv/cwd/env/geometry, confirms it, then kills the fallback and waits for success. A failed
promote leaves the fallback running and reports the failure.

#heading(level: 2)[Tabs, splits and side list]

- *Tabs* are per pane; the dock can be split horizontally or vertically.
- *Splits* have their own pane, tab strip and shell; closing the last tab closes the pane.
- At 7+ tabs or narrow widths, the tab list switches to a *vertical side list*. `Alt+1…9` switches
  by number; `Alt+Shift+↑/↓` moves selection/focus with wrap.
- Each tab has a label, kind (shell/agent), workspace tag and status dot/word.
- The *AGENTS strip* lists agent tabs with their status and a needs-you button.
- The *inbox* collects blocked/exited sessions and offers Focus/Reattach/Open last output.

#shot("../evidence/b8.2/ide-terminal-side-tabs.png", [The vertical side list at eight terminals, with status words and keyboard selection.])

#shot("../evidence/b8.2/ide-terminal-inbox.png", [The "Sessions that need you" inbox: blocked/exited rows with reattach choices.])

#heading(level: 2)[The launcher]

New terminals can be a default shell, a detected agent/TUI, a recent session, or custom argv.

- The Agents rows come from the engine's preset detection. Detection is cached for 60 seconds; *Refresh*
  bypasses the cache. A missing CLI is shown with its reason, not a dead button.
- The exact argv is displayed and launched verbatim. There is no shell-quoting reconstruction.
- For Claude Code, the documented `--mcp-config <absolute path>` is appended only when the project
  `.mcp.json` exists, parses and contains the codedon entry. No flag is invented for other CLIs.
- Recent/Relaunch rows preserve the argv array, cwd and workspace.

#shot("../evidence/b8.2/ide-terminal-launcher.png", [The terminal launcher: detected agents, the exact argv and the resume rows.])

#shot("../evidence/b8.8/ide-terminal-agents.png", [Agent terminal tabs with status, the AGENTS strip and the receipt action on an exited agent.])

#heading(level: 2)[Paste guard]

A paste is intercepted before xterm sees it. If the pasted text is multi-line or contains control
characters, a modal appears:

- names the tab and full session id, and the line count;
- shows numbered lines; C0/DEL characters render as `^C`, `^[`, `^?` with a legend;
- Cancel is focused; Escape/outside-click cancel; Enter cancels;
- Send writes the exact text (stripping only the final break when bracketed-paste mode is off);
- focus is trapped and restored to the terminal textarea.

Single-line pastes and typed input are not guarded. The guard's decision is a pure model plus a modal,
so it is testable independently of the terminal.

#shot("../evidence/parity/ide-terminal-paste-guard.png", [The paste guard: scope, numbered lines, visible control pictures, Cancel/Send.])

#heading(level: 2)[Restore and transcripts]

On startup, if a terminal layout is saved, the shell offers per-tab choices: *Reattach*, *Reopen*,
*Resume*, *Relaunch*, *Skip*, or *Not now*. It explains when the daemon no longer holds the
processes ("processes are gone"). Reopen replays a bounded tail of raw output before the fresh prompt;
alternate-screen sessions skip replay with a reason.

*Transcript* downloads the daemon's bounded raw recording (or the fallback journal) with metadata and
SHA-256. The UI says whether the producer was the daemon or the fallback. Transcripts are evidence,
not a full session recording.

#shot("../evidence/b8.2/ide-terminal-restore.png", [Restore dialog with per-tab choices and the "processes are gone" honesty.])

#heading(level: 2)[Control environment and CLI]

Every session gets:

```text
CODEDON_TERMINAL_SESSION   session id
CODEDON_TERMINAL_SOCKET    daemon endpoint
CODEDON_TERMINAL_TOKEN     daemon token, child env only
CODEDON_TERMINAL_CLI       codedond binary for the CLI
CODEDON_WORKSPACE          workspace tag
```

The token is never shown in the UI, JSON output, logs or the fallback journal. An agent inside the
session can control it:

```text
codedond terminal status
codedond terminal list --json
codedond terminal create --argv cargo --argv test
codedond terminal read <id>
codedond terminal send <id> --text "cargo test"
codedond terminal wait <id> --for exit --timeout 300
codedond terminal resize <id> --cols 120 --rows 40
codedond terminal close <id>
codedond terminal transcript <id> --out transcript.txt
```

`rename`/`focus` are engine presentation facts; the rest go directly to the daemon. Exit codes: 0
observed, 1 fatal, 2 usage, 3 no daemon/engine or session, 4 refused/timeout. The terminal CLI is also
shipped as a recovery tool.

#heading(level: 2)[Status and attention]

Agent tabs show a status word: starting, working, waiting, attention, done, exited or unknown.
Status can be declared by the agent integration or derived from the PTY. *Attention is a heuristic*
when derived: OSC 9/777/99, BEL, blocked-prompt tokens, a short `?`, or a nonzero exit, after a quiet
window. It is labelled `needs you (heuristic)` and never overrides a certain `exited`/`done`.

Only one deduped notice is raised per tab/status while unfocused. The OS notification and in-app strip
use the same key, so polling cannot create a storm.

#heading(level: 2)[Terminal troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Daemon unavailable], [The fallback works; read the exact reason, click Start daemon, or check the sidecar path/runtime.],
  [Restore says processes are gone], [The daemon restarted or the session expired; Reopen starts a fresh shell with the saved argv/cwd, or Relaunch an agent.],
  [Paste opens no dialog], [It was single-line or had no control characters; that is unguarded by design.],
  [Output is garbled], [Check the terminal encoding/locale; xterm expects UTF-8 and a UTF-8 locale for correct wide/combining characters.],
  [Agent tab never becomes ready], [Check the agent CLI detection and its argv; some TUIs need a PTY size before they render.],
  [CLI says terminal_scope], [The injected token is pinned to `CODEDON_TERMINAL_SESSION`; do not pass another session id from inside it.],
  [No control env], [Fallback sessions are session-only; start the daemon for full control.],
  [Close hides a live session], [Closing the window detaches the last fallback subscriber and closes it; daemon sessions remain and can be reattached.],
)
