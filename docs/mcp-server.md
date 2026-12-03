# mcp-server — the shipped MCP surface (`codedon-mcp`)

*Current state of the MCP server this repo builds: **62 tools / 7 resources / 7 templates**,
`INSTRUCTIONS_VERSION` `codedon-mcp/6`, digest-pinned, dual-era (`2026-07-28` modern +
`2025-11-25` legacy `initialize`), one implementation for **stdio** and **Streamable HTTP**.*

The server is a **thin client of the engine's `/v1` API**: it never links the engine, the agent
stack, the terminal crate or core (`tools/check_dag.py` enforces the edge). Every handler is one
engine call (a small number compose two routes, named below); a capability that does not exist is a
`/v1` route away, never a second implementation here. The whole surface is declared in
`crates/mcp/src/server.rs` (`TOOL_NAMES`, `description_for`, `tool_surface_digest`) and is reported
by `GET /v1/mcp` and `POST /v1/mcp/verify`.

## Transports

- **stdio** — the binary agents spawn (`command: "codedon-mcp"`), configured by
  `CODEDON_ENGINE_URL` + `CODEDON_ENGINE_TOKEN` (or `CODEDON_ENGINE_TOKEN_FILE`). A missing engine
  fails closed: one actionable line and exit 3, never a half-working tool list.
- **Streamable HTTP** — mounted by the engine at `POST /v1/mcp` inside the normal authenticated
  router (bearer token, Host/Origin, contract header). `GET /v1/mcp` is the status row; legacy
  `Mcp-Session-Id` clients get a session, modern clients are served statelessly.
- **`POST /v1/mcp/verify`** spawns the **real stdio binary**, runs `initialize` → `tools/list` →
  `resources/list` → `resources/templates/list` → `server/discover` → modern `tools/list`, and
  reports the era, counts, digest, latency and `instructions_version`. "The server loads" is
  measured, not promised.

## Tool table

The tool list is a contract: the digest is FNV-1a-128 over the sorted `name\0description` pairs, and
`INSTRUCTIONS_VERSION` bumps whenever the surface changes.

### Workspaces, files, agents, receipts, doctor (17)

| tool | route(s) | notes |
| --- | --- | --- |
| `workspace_list` | `GET /v1/workspaces` | ids, roots, trust |
| `workspace_get` | `GET /v1/workspaces/{id}` | one registration |
| `workspace_register` | `POST /v1/workspaces` | trust is explicit |
| `files_list` | `GET /v1/files` | one level, ignore-filtered, bounded |
| `files_stat` | `GET /v1/files/stat` | size/digest/sensitive flag |
| `files_read` | `GET /v1/files/read` | bounded UTF-8, optional line window |
| `files_search` | `POST /v1/search/content` or `GET /v1/search/symbols` | `mode:"symbol"` switches |
| `files_replace` | `GET /v1/files/read` + `PUT /v1/files/write` | dry-run by default; exact-match + base digest |
| `agents_sessions` | `GET /v1/agents/sessions` | state/harness/policy/tier/queue counts |
| `agents_prompt` | `POST /v1/agents/sessions/{id}/prompts` | same caps as the UI |
| `agents_cancel` | `POST /v1/agents/sessions/{id}/cancel` | turn / queue halt |
| `agents_queue` | `GET /v1/agents/sessions/{id}/queue` | verbatim rows |
| `receipt_list` | `GET /v1/receipts` | sealed receipts + derived verdicts |
| `receipt_create` | `POST /v1/receipts` | draft from T4 evidence |
| `receipt_verify` | `POST /v1/receipts/{id}/verify` | re-derive and compare |
| `receipt_export` | `POST /v1/receipts/{id}/export` | in-toto Statement v1 + DSSE |
| `doctor` | `GET /v1/health` + `GET /v1/agents/probe` | engine facts + sandbox probe |

### Terminal control (11)

The terminal tools are a thin client of the engine's `/v1/terminal/*` proxy (schema revision 14);
the engine is the only process that resolves the `codedon-terminald` socket/token. `argv` is the
**only** exec form a tool declares — there is no tool field for the engine's `command` string, so no
MCP call can run a line through a platform shell.

| tool | route(s) | privilege / honesty |
| --- | --- | --- |
| `terminal_list` | `GET /v1/terminal/sessions` | read |
| `terminal_read` | `GET /v1/terminal/sessions/{id}/screen` | read (character cursor) |
| `terminal_send` | `POST /v1/terminal/sessions/{id}/input` | types into a PTY; the permission-menu guard is always on; `input_accepted` never means "turn started" |
| `terminal_wait` | `POST /v1/terminal/sessions/{id}/wait` | read/poll; a timeout is `satisfied:false` |
| `terminal_create` | `GET /v1/workspaces/{id}` + `POST /v1/terminal/sessions` | **spawns a process as the user**; argv-only, `cwd` workspace-relative (omitted = the workspace root), registered **trusted** workspace required |
| `terminal_split` | `POST /v1/terminal/sessions/{id}/split` | **spawns a process** in the parent's workspace/cwd; the shell applies the layout |
| `terminal_rename` | `POST /v1/terminal/sessions/{id}/rename` | tab label (engine store; trimmed/collapsed/≤48 chars) |
| `terminal_focus` | `POST /v1/terminal/sessions/{id}/focus` | records **intent**; returns `applied:false`, `applies_to:"shell"`, `live` |
| `terminal_resize` | `POST /v1/terminal/sessions/{id}/resize` | advisory (`advisory:true`); the shell's next frame may win |
| `terminal_close` | `DELETE /v1/terminal/sessions/{id}` | **ends the process** (fenced kill); a changed incarnation is a typed `outcome:"refused"` |
| `terminal_transcript` | `GET /v1/terminal/sessions/{id}/transcript` + `PUT /v1/files/write` | **writes a file** into a trusted workspace; returns metadata, workspace path and the written SHA-256 — the raw recording, never a rendered screen |

Safe caps, applied before any network trip: `argv` ≤64 entries × ≤4,096 chars (empty array and empty
`argv[0]` refused, NUL refused), `cols`/`rows` 1..=1000, `kind` `shell|agent|app`, `direction`
`right|down`, `label` ≤512 chars. `cwd`/`path` are parsed as root-relative paths (absolute paths and
`..` refused by the type). The transcript text is the daemon's bounded 1 MiB recording; if its lossy
decode exceeds the 1 MiB file-write cap the tool refuses `transcript_too_large` with the metadata and
the caller pages with `terminal_read`.

### Computer use (10, schema revision 22)

The computer tools are a thin client of the engine's `/v1/computer/*` routes (docs:
[`computer-use-app.md`](computer-use-app.md)). The engine owns the native driver
(`codedon-computer`), the safety/consent re-check and the append-only action log; the MCP server
never opens a window handle and declares no field that could carry a raw shell command or an
arbitrary virtual key. The closed vocabularies (action names, element paths, key names, system
shortcuts) are validated before the network call, and a refuted policy check is a tool error the
model can read.

| tool | route(s) | privilege / honesty |
| --- | --- | --- |
| `computer_status` | `GET /v1/computer/status` | driver capabilities + the safety policy; macOS/`off` is a typed unavailable |
| `computer_list_apps` | `GET /v1/computer/apps` | read; elevated/password-manager flags |
| `computer_list_windows` | `GET /v1/computer/windows` | read; bounds + the same flags |
| `computer_tree` | `POST /v1/computer/tree` | read; bounded depth/nodes; element ids are snapshot-scoped |
| `computer_screenshot` | `GET /v1/computer/screenshot` | read; PNG + SHA-256 + dimensions |
| `computer_action` | `POST /v1/computer/action` | **T1** one UIA pattern on one snapshot element; a stale snapshot/element is typed |
| `computer_type` | `POST /v1/computer/type` | **T2** raw text; `consent:true` required, foreground target required, focus never stolen |
| `computer_key` | `POST /v1/computer/key` | **T2** ≤8 bounded keys + shift/control/alt; system shortcuts refused; consent required |
| `computer_wait` | `POST /v1/computer/wait` | read/poll; text/enabled/window-title; a timeout is `matched:false` |
| `computer_audit` | `GET /v1/computer/audit` | read; the append-only action log, newest first, window/limit/offset |

Every mutation answers with the engine receipt (`sent`, `effect_verified`, before/after snapshot
ids, audit id); "the call returned" is never reported as "the effect happened". Password managers,
elevated/inaccessible processes and the system shortcuts are refused for every tier.

### Library (11)

| tool | route(s) |
| --- | --- |
| `library_search` | `GET /v1/library/entries` |
| `library_record` | `GET /v1/library/entries/{id}` |
| `library_context` | `GET /v1/library/entries/{id}/context` |
| `library_formats` | `GET /v1/library/formats` |
| `library_bundles` | `GET /v1/library/bundles` |
| `library_plan` | `GET /v1/library/plan` |
| `library_evidence` | `GET /v1/library/evidence` |
| `library_attribution` | `GET /v1/library/attribution` |
| `library_copy` | `POST /v1/library/entries/{id}/copy` |
| `library_licence_bundle` | `POST /v1/library/licence-bundle` |
| `library_verify` | `POST /v1/library/verify` |

`library_copy`/`library_licence_bundle` write only inside a trusted workspace and refuse
`NOASSERTION` records; `library_*` reads never migrate or rewrite the configured library root.

### Scaffold/vend jobs and clone rows (5)

| tool | route(s) |
| --- | --- |
| `library_scaffold` | `POST /v1/library/scaffold` (durable B3 job; `confirm` implied) |
| `library_vend` | `POST /v1/library/entries/{id}/vend` (durable job) |
| `repo_list` | `GET /v1/clones` |
| `repo_create` | `POST /v1/clones` (durable job; `confirm` implied) |
| `repo_pull` | `POST /v1/clones/{name}/pull` (durable job; `confirm` implied) |

### Format sidecar (5) and extras/index (3)

| tool | route(s) | notes |
| --- | --- | --- |
| `fmt_capabilities` | `GET /v1/convert/capabilities` | the `fmtmcp` sidecar's own capability document |
| `fmt_detect` | `POST /v1/convert/detect` | bytes-first identification with evidence |
| `fmt_inspect` | `POST /v1/convert/inspect` | per-family summary |
| `fmt_extract_text` | `POST /v1/convert/extract` | DOCX body story / MD / HTML / text (PDF text unsupported) |
| `fmt_convert` | `POST /v1/convert/file` | md/txt/html through the sidecar |
| `library_extras` | `GET /v1/library/extras[/{id}]` | seven presentation indexes |
| `repo_index` | `POST /v1/repos/index` | native bounded scan (owned clone or trusted workspace dir) |
| `repo_index_search` | `GET /v1/repos/index[/{id}]` | catalogue + substring search |

## Resources and resource templates (7 / 7)

Resources: `workspace://overview`, `doctor://report`, `settings://schema`, `library://overview`,
`library://claims`, `library://formats`, `library://attribution`.

Templates: `session://{id}`, `session://{id}/events?since={seq}`, `file://{workspace}/{path}`,
`receipt://{id}`, `library-record://{id}`, `library-context://{id}`, `library-file://{id}/{path}`.

The engine's event bus is workspace-level, not resource-level, so `resources/subscribe` /
`subscriptions/listen` are deliberately not declared (a subscription this server cannot key would be
a lie). `tasks/*` is likewise not declared: no tool blocks past its own timeout. The full refusal
list with reasons is in `UNDECLARED` and appears on the `/v1/mcp` status row.

## Errors, caps and policy

- Tool failures are **tool errors the model can read**, not opaque protocol errors: engine error
  envelopes are projected as `{code, message}` tool errors with the engine's stable code
  (`unavailable`, `invalid_request`, `workspace_not_trusted`, `agent_policy_denied`, …).
- Bad arguments are refused **before** the network call and name the field.
- A tool whose capability the build cannot honour is not advertised at all.
- Policy is the engine's: the MCP server cannot widen a session's policy, answer a permission
  request, or bypass the secret classifier/trust gate of a write. It never accepts a URL or a token
  as a tool argument; the only credential it holds is the engine token from its own environment.

## Verifying it

```pwsh
cargo test -p codedon-mcp                            # lib + the fake-engine stdio round trip
cargo test -p codedond --test mcp_tools               # real stdio → real engine → fmt sidecar
cargo test -p codedond --test mcp_terminal           # trust/argv/unavailable gates (always on)
$env:CODEDON_TERMINALD_BIN = "<checkout>/vendor/terminald/target/debug/codedon-terminald.exe"
cargo test -p codedond --test mcp_terminal -- --ignored   # the real terminal journey
```

`POST /v1/mcp/verify` is itself a test (it spawns the real binary); `GET /v1/mcp` reports the pinned
count/digest the shell's MCP card reads. The terminal-control follow-up is recorded in
[`gaps-mcp-terminal.md`](gaps-mcp-terminal.md); the library/tools phases in
[`gaps-library.md`](gaps-library.md) and `scaffold-phase-b1-evidence.md`.
