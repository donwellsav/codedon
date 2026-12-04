#import "lib.typ": *

#heading[Agents: ACP sessions, terminals and review]

codedon treats an agent as a process with a protocol, not as a chat API. Agents run in terminal
sessions or through an ACP (Agent Client Protocol) adapter; their filesystem operations are gated by
the engine, their permissions are explicit, and their work can be reviewed and sealed as evidence.

#diagram("diagrams/agent-flow.svg", [The agent loop: preset → PTY → ACP → permissions → review → evidence.])

#heading(level: 2)[Launching an agent]

Agents can be launched from:

- the terminal launcher (Agents list), which uses the detected CLI and exact argv;
- the Agents activity's *Changes* tab, which lists presets and starts a session;
- the command palette (`Agent: …` commands) and the activity chords.

Preset detection is a bounded PATH probe, cached for 60 seconds. The row shows the detected version
and path, or the missing reason. *Refresh* bypasses the cache. codedon never installs a harness into
a session silently; adapter installs are explicit and durable jobs.

#heading(level: 2)[ACP session model]

For ACP-capable adapters the engine acts as the client:

- `session/new` establishes the session with the workspace/cwd and capabilities;
- prompts are sent as turns; the adapter streams messages, thoughts, tool calls, plans and
  permission requests;
- the engine persists session/turn rows, queue state and a JSONL transcript;
- events are bounded and replayable through the SSE ring; a gap resets the transcript rather than
  presenting an incomplete stream as complete;
- permission cards are answered through the engine route, with the decision audited;
- cancellation/restart/close are explicit operations; a crashed adapter is reported, not restarted
  silently.

`session/load` is used for resume when the adapter advertises it. If it does not, replay is refused
with a reason; codedon does not invent a conversation from stored prose.

#heading(level: 2)[Chat surface]

#shot("../evidence/b8.8/ide-agents.png", [Agents → Chat: session rail, transcript with tool/plan cards, permission cards, queue strip, sandbox/MCP status.])

The Chat tab contains:

- *session rail* with active/historical sessions and start/stop controls;
- *transcript* with closed row kinds (message, thought, tool, plan, child, notice, compact, status,
  error, unknown count), sequence dedupe and a 400-row render bound;
- *permission cards* for tool/file/network asks, with Allow/Allow always/Deny/Esc;
- *queue strip* for prompts sent while a turn is running;
- *sandbox banner* with the measured tier and what it does/does not cover;
- *MCP status* and a link to the MCP wiring trust dialog.

#heading(level: 2)[Permissions]

The permission matrix is explicit. A request that needs approval opens a modal with a focus trap and
keyboard paths. Decisions are audited with the policy digest/nonce. `Allow always` remembers the
request kind for the session; it does not grant a blanket OS permission.

The permission card names the tool/operation and the path where applicable. If you do not want the
agent to touch a workspace, do not trust the workspace; do not rely on the agent to ask.

#heading(level: 2)[Queue and outbox]

Prompts can be queued before or during a turn. The queue supports edit, reorder, remove, clear, retry
and cancel. The outbox is the engine's send path. A failed prompt halts the queue with the adapter's
error and a reason; a retry is explicit. Limits (count/chars) are shown in the UI and enforced by the
engine.

#heading(level: 2)[Review and changes]

#shot("../evidence/b8.8/ide-agent-changes.png", [Agents → Changes: presets, MCP wiring, history/resume, adapter install and receipt draft.])

*Review* shows the agent's diff as a reference summary plus hunks. Each hunk can be accepted
(staged) or reverted (discarded) through the engine's review routes. The same parser and hunk ids are
used by the Git SCM surface, so a review hunk and a Git hunk refer to the same edit.

*Changes* collects:

- preset rows and launch actions;
- MCP wiring status and the trust dialog;
- history/resume/transcript;
- adapter install (durable job);
- receipt draft from the session.

#shot("../evidence/b8.8/ide-agent-mcp-trust.png", [The MCP wiring trust dialog: names the exact file and states that the agent already has local privileges.])

#heading(level: 2)[MCP wiring]

Agents discover codedon tools through `codedon-mcp`. The writer merges the codedon entry beside other
servers, preserves unknown keys, writes atomically with a `.bak-<UTC>` backup, refuses VCS/secret
paths and caps file size. It never silently rewrites an agent's config. The trust dialog tells you the
absolute file being changed and what the agent gains. Project-level and global wiring are separate;
a snippet-only mode returns `written:false`.

#heading(level: 2)[Sandbox and honesty]

The engine probes the sandbox once per session and records a tier: Job Object/process-group tree
containment, filesystem scope, network openness and OS-level restrictions. Every shipped tier keeps
the network open. The UI prints the tier and the limitations; it never says "sandboxed" when only a
process group was applied. Agents can still be dangerous inside a trusted workspace; review is the
control.

#heading(level: 2)[History and resume]

Sessions survive engine restarts in SQLite. The History list shows what is available. Resume starts a
fresh session and asks the adapter to load the previous one where advertised. Transcript replay is a
read of stored events; it is not a live session. A session whose adapter is gone is shown with the
reason instead of a resume button that cannot work.

#heading(level: 2)[Adapter installs]

The Agents → Changes tab and Settings → Adapters install pinned adapters as durable jobs with
progress/log/cancel/retry. The installer verifies pinned SHA-256 before extraction and has rollback.
Installed adapters are detected by the same registry; a missing adapter is a typed refusal.

#heading(level: 2)[Receipt bridge]

An exited agent tab offers *Collect receipt…*. The engine creates a draft with the session, model,
tier, turn evidence and the review/hunk records. The draft is *not* a verified receipt: open it in
Receipts, inspect the evidence, sign/seal if appropriate. A workflow can also collect its own
command/check steps as evidence; see Chapter 14.

#heading(level: 2)[Agent troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Preset is missing], [The CLI is not on PATH or the cache is stale. Click Refresh; install the CLI or set its path.],
  [Agent starts but never responds], [Check the adapter/protocol mode and the terminal output. A TUI may not speak ACP; use the terminal launch instead.],
  [Permission card is not answered], [The turn is waiting by design. Answer it; the queue does not skip permissions.],
  [Queue halted], [Read the adapter error; retry/remove the failed prompt. A halt is not a silent retry loop.],
  [MCP tools absent], [Check the MCP wiring tab, restart the agent, and verify `codedon-mcp` is the configured command.],
  [Resume is disabled], [The adapter did not advertise session/load; replay is intentionally refused.],
  [No receipt draft], [The session must be exited and have turn evidence; a running session has no final evidence.],
)
