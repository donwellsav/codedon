# gaps-mcp-terminal — the terminal-control MCP surface (and what is honestly left)

*2026-12-03, MCP terminal-control follow-up. Scope: `docs/PARITY-GAPS.md` row 297 ("Terminal control
API … MCP 4 terminal tools", row 293's MCP surface, and §4's terminal row), plus the terminal rows
28–31/35 in [`gaps-terminal.md`](gaps-terminal.md). This record closes the gap between the engine's
**eleven** `/v1/terminal/*` routes (schema revision 14) and the **four** terminal tools the MCP server
declared.*

**The one-line result.** `crates/mcp/src/server.rs` now declares **eleven** `terminal_*` tools — the
four agent verbs (`terminal_list/read/send/wait`) plus the seven control verbs the UI already used
(`terminal_create/split/rename/focus/resize/close/transcript`). Every one is still a thin `/v1` call;
no route, wire type or contract revision changed (the wire stays at **revision 20**, 238 route
templates). The new surface is **argv-only** (no tool schema has the engine's `command` string), gated
on a **trusted registered workspace** for the two calls that spawn a process or write a file,
argument-checked before any network trip, and honest where the engine is honest: `focus` never claims
it applied focus, a fenced-close mismatch is the engine's typed `outcome:"refused"`, and a transcript
returns its **metadata + workspace path + SHA-256** rather than pretending a 1 MiB raw recording is a
rendered screen. The declared surface is now **52 tools / 7 resources / 7 templates**,
`INSTRUCTIONS_VERSION` = `codedon-mcp/5` (a tool-surface change bumps it).

---

## 1. The tools, and the route each one calls

| tool | engine route | privilege |
| --- | --- | --- |
| `terminal_list` | `GET /v1/terminal/sessions` | read |
| `terminal_read` | `GET /v1/terminal/sessions/{id}/screen` | read |
| `terminal_send` | `POST /v1/terminal/sessions/{id}/input` | **types into a PTY** (confirmation-menu guard always on) |
| `terminal_wait` | `POST /v1/terminal/sessions/{id}/wait` | read/poll (a timeout is `satisfied:false`) |
| `terminal_create` | `GET /v1/workspaces/{id}` then `POST /v1/terminal/sessions` | **spawns a process as the user** inside a trusted workspace |
| `terminal_split` | `POST /v1/terminal/sessions/{id}/split` | **spawns a process** in the parent's workspace/cwd |
| `terminal_rename` | `POST /v1/terminal/sessions/{id}/rename` | presentation metadata (engine store) |
| `terminal_focus` | `POST /v1/terminal/sessions/{id}/focus` | records **intent** only (never applied by this server) |
| `terminal_resize` | `POST /v1/terminal/sessions/{id}/resize` | advisory geometry (the shell may win) |
| `terminal_close` | `DELETE /v1/terminal/sessions/{id}` | **ends the process** (fenced kill) |
| `terminal_transcript` | `GET /v1/terminal/sessions/{id}/transcript` then `PUT /v1/files/write` | **writes a file** inside a trusted workspace |

No new route, handler, wire type or golden case was added: the tools call the routes the terminal
dock already exercises (`crates/engine/src/http/terminal.rs`), and the engine remains the only writer
that resolves the daemon token. `codedon-mcp` never links `codedon-terminal`, `codedon-core` or the
engine (the DAG edge is unchanged).

## 2. Security model: argv only, trust-gated, token engine-side

- **No raw shell.** `terminal_create`/`terminal_split` expose `argv: string[]` and nothing else. The
  engine's `TerminalCreateRequest.command` string (which runs through the platform shell) is not
  declared by any tool, so an MCP caller cannot express a shell line at all. This is the tool-side
  half of the daemon's `exec-argv-v1` contract; the engine still refuses `argv` + `command` together
  for its UI callers.
- **Argument validation before the network.** `argv` is refused when empty (omit it to run the
  platform shell), when `argv[0]` is empty, when any entry contains a NUL, at more than 64 entries,
  or at more than 4,096 characters per entry. `cols`/`rows` are `1..=1000`, `kind` is
  `shell|agent|app`, `direction` is `right|down`, and `label` is capped at 512 characters before the
  engine's own trim/collapse/48-character cleaning. A refusal names the field in a typed
  `invalid_request` tool error and happens before any HTTP call.
- **Workspace trust gate.** `terminal_create` and `terminal_transcript` resolve the registered
  workspace with `GET /v1/workspaces/{id}` and refuse an untrusted folder with
  `workspace_not_trusted` **before** the daemon or the file write is contacted. The canonical
  workspace id is also the daemon's `ws-…` tag, and `cwd`/`path` are parsed as
  `codedon_model::RootRelativePath` (absolute paths and `..` are refused by the type) and joined onto
  the workspace root, so the two calls cannot act outside the folder the user trusted. The
  metadata-only calls (`rename`/`focus`/`resize`) and the read/input calls keep the routes' own rules:
  they operate on an explicit `term-…` id and do not need a workspace tag, exactly like the UI.
- **Tokens stay engine-side.** The stdio server is configured with `CODEDON_ENGINE_URL` + the engine
  token (env/token file) and speaks only to the engine's loopback `/v1`. No tool argument accepts a
  URL or a token, and the `codedon-terminald` token/socket never reaches the MCP server — the engine
  resolves and holds it, as it does for the shell.
- **Honesty, not optimism.** `terminal_focus` projects the engine's answer as
  `intent_recorded` + `applied:false` + `applies_to:"shell"` + `live`; it can never report that a
  GUI moved. `terminal_close` keeps the engine's `409` body as a structured `outcome:"refused"` (with
  `refused_reason`) instead of flattening it into an opaque error. `terminal_resize` marks its answer
  `advisory:true`. `terminal_send`'s confirmation-menu guard is hard-coded on (an agent does not
  answer a human's permission menu), and `terminal_wait`'s timeout stays `satisfied:false`.

## 3. Transcript: metadata, path and SHA-256 — never a fake screen

The engine's transcript route returns the daemon's **bounded raw recording** (1 MiB): raw bytes
decoded lossily, with `truncated`/`alt_screen_*` facts and no cursor. The MCP tool writes that text
into the trusted workspace through the same `PUT /v1/files/write` route the editor uses (retrying
once with `create:true` when the destination is new) and returns:

```json
{
  "metadata": {"session_id": "term-…", "incarnation_id": "…", "command_line": "…", "cwd": "…",
               "cols": 100, "rows": 30, "started_at_ms": 0, "ended_at_ms": 0,
               "exit_code": 0, "is_alive": false,
               "retained_bytes": 812, "total_bytes": 812, "truncated": false,
               "alt_screen_seen": false, "alt_screen_active": false},
  "workspace": "ws-…",
  "path": "logs/mcp-session.txt",
  "sha256": "<64 lowercase hex>",
  "bytes": 812,
  "created": true,
  "changed": true,
  "media_type": "text/plain",
  "note": "raw recording … not a rendered screen"
}
```

- `sha256` is the `PUT /v1/files/write` answer's digest of the exact bytes written (the test re-hashes
  the file it reads back), and `bytes` is the written length; `path` is workspace-relative.
- The raw text never enters the tool result (a response is not a 1 MiB payload); the file is the
  artifact. If the lossy UTF-8 decode of a 1 MiB recording expands past the engine's 1 MiB
  single-file write cap, the tool refuses with `transcript_too_large` and the metadata, and the
  caller pages the live output with `terminal_read` — no silently truncated file is ever written.
- The alternate-screen caveat stays in the answer's `note` (and `alt_screen_seen`), because an
  alternate-screen session's recording reads back as escape sequences, not as the frame it drew.

## 4. Tests and evidence

Rust (`cargo test` with the pinned 1.99.0 toolchain):

- `crates/mcp/src/server.rs` — 15 lib tests pass. New cases pin the 52-tool surface (and that the
  eleven `terminal_*` names are declared), argv caps/NUL/empty-program, kind/geometry/label
  vocabulary, `cwd` confinement (absolute and `..` refused, omitted = workspace root), the focus
  projection (`applied:false`), and transcript metadata extraction (raw `text` dropped).
- `crates/mcp/tests/fake_engine.rs` — 1 integration test: the **real stdio server against a
  hand-rolled `/v1` fake engine**. It records the exact request bodies and asserts the wire the
  server actually sends — `terminal_create`'s body is argv-only (`command` absent), `cwd` resolved
  against the workspace root, workspace tag/kind/geometry/label; an untrusted workspace never
  reaches the create route; split/rename/resize/focus map to their routes and focus reports
  `applied:false`; an engine `503` envelope becomes a typed `unavailable` tool error; the transcript
  body carries the raw text exactly once and the answer's path/SHA-256 match it; a `409` fenced
  close is the typed `outcome:"refused"` result. This is the fake-engine half; the engine gates
  below are the real-engine half.
- `crates/engine/tests/mcp_terminal.rs` — **2 tests, 1 always-on**: the always-on test spawns the
  **real `codedon-mcp` binary** against a **real `codedond`** with a terminal data directory that has
  no daemon. It asserts `GET /v1/mcp` reports **52 tools** and `POST /v1/mcp/verify` reports **52
  tools** / `codedon-mcp/5`, lists the eleven terminal tools, proves the trust gate
  (`workspace_not_trusted` on an untrusted folder), the pre-network argument refusals
  (`invalid_request` + field), and that **every** terminal tool answers the typed `unavailable` tool
  error naming the daemon — no fabricated session, no panic. The `#[ignore]` test (run with
  `CODEDON_TERMINALD_BIN` set) drives a **real `codedon-terminald`** through MCP:
  argv create with a workspace-relative `cwd`, screen read, send + marker read back, rename cleaning,
  advisory resize, focus (`applied:false`, `intent_recorded:true`), split, transcript to the
  workspace (path/SHA-256/file bytes verified through `/v1/files/*`), the wrong-incarnation fenced
  close returning `outcome:"refused"`, and both closes ending. It passed on this host:
  `cargo test -p codedond --test mcp_terminal -- --ignored` → **1 passed**.
- `crates/engine/tests/mcp_tools.rs` — the existing real stdio round trip now expects and lists
  **52 tools**; it passes (the shared stdio client moved to `crates/engine/tests/support/mcp.rs` so
  the two gates cannot drift apart).
- `crates/engine/src/http/mcp.rs` — the status-row unit test pins `digest.count == 52`.
- Probes/fixtures: `apps/codedon/e2e/bridge.ts`'s fake `mcp_status`/`mcp_verify` rows and
  `e2e/agent.spec.ts`'s expectation now read 52 tools / `codedon-mcp/5` (the UI renders the count
  verbatim; no UI source changed).

Error-path proof in the always-on test, for the record: create/split/rename/focus/resize/close/
transcript/read each answered `{code:"unavailable", message:"… daemon …"}`, and the two trust/argv
refusals returned before the daemon was contacted.

## 5. Honest remainder

1. **Only the create/transcript calls gate on trust.** That mirrors the routes: `terminal_send`/
   `terminal_close`/`terminal_read` operate on an explicit `term-…` id the caller already knows (the
   UI's agent supervision contract), so an agent that knows an id can type into or end that session
   even if its workspace tag is untrusted or absent. The trust gate protects **creating** a process
   and **writing** a file, not supervising an existing pane; widening it to every call would break
   the agent-supervises-the-human case and is not claimed.
2. **`terminal_focus` still cannot move another process's focus.** The shell applies the recorded
   intent; the tool reports `applied:false` by construction. A shell that never reads the focus
   record is a product gap outside MCP.
3. **Transcripts are bounded raw recordings.** The daemon drops the head at 1 MiB (`truncated`); the
   tool does not reconstruct scrollback and the `transcript_too_large` refusal exists because a
   lossy decode can exceed the file-write cap. `terminal_read` remains the live-screen cursor tool.
4. **No MCP-side pane layout.** `terminal_split` reports `split_from`/`direction` like the route; the
   pane tree, ratios and placement stay the shell's. The engine's label/kind/focus store is per data
   directory (last write wins); that is unchanged.
5. **The real-daemon MCP journey is `#[ignore]`**, like the existing route-level journey: it needs a
   built `codedon-terminald` (`CODEDON_TERMINALD_BIN`). The always-on test covers the unavailable and
   refusal paths only.
6. **No contract revision.** The tools ride existing revision-20 routes and types; the only surface
   change is the MCP tool list (52/7/7) and `INSTRUCTIONS_VERSION`. The contract goldens are
   untouched.
7. **Real-webview/OS-level checks are unchanged** from the terminal follow-up: this phase adds no UI
   surface, so the WebView2/WKWebView proxy runs and the `[NOT RUN]` screen-reader/real-toast gates
   stand as recorded in `docs/parity/WEBVIEW-A11Y.md`.
