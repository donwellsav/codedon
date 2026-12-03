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
fallback**. The fallback is honest about its trade-offs: sessions are not durable, not
multi-client, and have no attention heuristic. The panel says which backend served the pane.

## Terminal control for agents

The engine exposes eleven control routes (schema revision 14): `create`, `split`, `rename`,
`focus`, `resize`, `close`, `transcript`, plus the agent verbs `list`, `read`, `send`, `wait`.
Create/split take **argv only** — no shell line is built — and are gated on a trusted workspace.
The same eleven verbs are MCP tools, so an agent can drive a terminal the user is also watching.

## Restore and transcripts

On startup the shell offers the persisted layout and per tab can Reattach (daemon session),
Reopen or Resume (agent CLI) or Skip. Reopen replays a bounded raw tail (256 KiB per tab, 1 MiB
total, line- and surrogate-safe) above a fresh prompt. The dock can save the pane's transcript to a
file; the engine reports the written path and its SHA-256.

## Paste guard

Pasting multiple lines asks for confirmation before sending, and control characters are shown as
pictures. The guard is deliberately conservative: a refused paste sends nothing.
