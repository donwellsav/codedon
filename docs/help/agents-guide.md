# Agents

codedon speaks the **Agent Client Protocol (ACP v1)** to external coding agents. The engine owns the
session state machine, the prompt queue, the permission bridge and the staging boundary; an agent
never edits the workspace directly.

## Starting a session

Open the **Agents** activity and pick a detected harness, or start from the terminal launcher. The
engine probes the adapter (bounded `PATH` lookup plus `--version`), records a 60 s detection cache,
and refuses with a typed reason when an adapter is missing. ACP v1 is the only protocol negotiated;
an adapter that answers a different version is torn down.

## The session model

- **Turn** — one prompt through the agent, with streamed tool calls.
- **Queue** — up to 50 unsent prompts; edit, remove, retry, reorder and clear are all session routes.
  A direct prompt is capped at 100 000 chars, a queued one at 32 000.
- **Permissions** — the agent asks; the session holds the pending permission and waits for an
  answer. The permission bridge never auto-approves a write or a command.
- **Cancel / restart** — a cancel requests cancellation; restart replaces the adapter process while
  keeping the session row. Four sessions per workspace may be live.
- **History / resume** — a settled turn is persisted in the session history. Resume needs the
  adapter to advertise `session/load`; when it does not, the UI offers the documented replay
  fallback and never claims a resume happened.

## Review before apply

Agent output is staged, not written. The session's diff shows the staged changes; the review panel
breaks them into hunks, and each hunk can be accepted or reverted. **Apply** writes the accepted
result through the engine's confined fs boundary; **Discard** drops the stage. A refused write is a
typed error, not a silent skip.

## Adapters and MCP

The adapter catalogue is detected, and a digest-pinned installer turns a managed install into a
durable job (`adapter_install`) with a bounded log, cancel and retry. The Agent config writer merges
`.mcp.json` for the workspace with a backup and a secret refusal, and the terminal launcher appends
the documented `--mcp-config <abs>` only when the project has a wired MCP file.

## Receipts

A settled turn can draft a receipt (`POST /v1/agents/receipt-draft`); the draft carries the turn
evidence, and the Receipts activity collects and verifies it. The agent does not grade its own work:
the verdict engine does.
