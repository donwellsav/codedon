# Terminal

The terminal is a **durable** session owned by the `codedon-terminald` daemon, not a child of the
window. Close the window and the shell keeps running; reopen and the dock reattaches to the same
session with its earlier output.

## The dock

Open the bottom dock's **Terminal** tab, then use the `+` menu:

- **New terminal** — a shell session in the current workspace;
- **Agents** — the detected agent CLIs (Claude Code, Codex, opencode, …) launched with the exact
  argv the engine detected; a resume row (`claude --resume`, `codex resume`,
  `opencode --continue`) is offered only when the CLI documents it;
- **Apps TUI catalogue** — the curated TUI rows;
- **Recent sessions** — reattach to a session from this workspace.

`Alt+1…9` selects tabs; with more than eight terminals the dock switches to a vertical side list
that also takes `Alt+Shift+↑/↓` for selection and focus.

## Daemon or in-process

`GET /v1/terminal/sessions` is a thin proxy to the daemon. If the daemon is missing, the terminal
panel offers a one-click start and, if the binary cannot run, the engine's **in-process PTY
fallback**. The fallback is honest about its trade-offs: a session is a real PTY owned by this app
process, so it is not daemon-durable; it fans out to every attached pane and closes when its last
pane detaches (or on an explicit kill). Its output is **journaled** under
`<app-data>/terminal/fallback/<session>/` (last 1 MiB, fsync bounded to 250 ms), so after a restart
the dock offers the scrollback **read-only** ("the process is gone") and Reopen starts a fresh
session with the recorded argv, cwd and environment — never a fake reattach. Fallback sessions also
get a documented **heuristic** attention flag (blocked prompts, OSC notifications, a BEL, a non-zero
exit), always labelled `heuristic` because it is a guess, and it can never override an exited/done
status. When the daemon becomes available, **Relaunch in daemon** creates a new durable session with
the same launch and ends the fallback only after the daemon confirms it.

## Terminal control for agents

The engine exposes eleven control routes (schema revision 14): `create`, `split`, `rename`,
`focus`, `resize`, `close`, `transcript`, plus the agent verbs `list`, `read`, `send`, `wait`.
Create/split take **argv only** — no shell line is built — and are gated on a trusted workspace.
The same eleven verbs are MCP tools, so an agent can drive a terminal the user is also watching.

Every session created by the app also receives a documented **control environment** so an agent
running *inside* it can drive its own session with the `codedond terminal` CLI (the same binary that
runs the engine daemon; `codedond terminal --help` lists the twelve verbs):

| variable | value |
| --- | --- |
| `CODEDON_TERMINAL_SESSION` | this session's durable id (the CLI's default target) |
| `CODEDON_TERMINAL_SOCKET` | the terminal daemon endpoint |
| `CODEDON_TERMINAL_TOKEN` | the daemon's per-start token (never displayed by the UI or the CLI) |
| `CODEDON_WORKSPACE` | the session's working directory, when known |
| `CODEDON_TERMINAL_CLI` | the absolute `codedond` path, so no `PATH` lookup is needed |

The in-process PTY fallback is honest about the difference: it receives the session/workspace/CLI
variables but **no** socket or token, because it has no daemon control channel. The token is never
shown in the terminal UI, written to a log, or journaled with a fallback session; it only enters the
child process's environment.

## Restore and transcripts

On startup the shell offers the persisted layout and per tab can Reattach (daemon session),
Reopen or Resume (agent CLI) or Skip. Reopen replays a bounded raw tail (256 KiB per tab, 1 MiB
total, line- and surrogate-safe) above a fresh prompt. The dock can save the pane's transcript to a
file; the engine reports the written path and its SHA-256.

## Paste guard

Pasting multiple lines asks for confirmation before sending, and control characters are shown as
pictures. The guard is deliberately conservative: a refused paste sends nothing.
