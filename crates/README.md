# crates/

This directory holds the Rust workspace members. The layout is the product's structure, not
tidiness: dependency direction is a hard rule enforced by `tools/check_dag.py` and by CI
(`docs/rebuild-core-architecture.md` §3.2, §3.4).

## Present at scaffold step 4

| directory | package | depends on (workspace) | responsibility |
| --- | --- | --- | --- |
| `model/` | `codedon-model` | — | ids · paths · workspace · file · diff · session/receipt references · event envelope (no IO) |
| `api/` | `codedon-api` | `codedon-model` | `/v1` wire contracts + error codes + event/SSE types + contract/version gate |
| `core/` | `codedon-core` | `codedon-model` | workspace registry · fs boundary · jobs · events · git · tasks |
| `storage/` | `codedon-storage` | `codedon-model` | SQLite open/pragmas · hand-rolled migrations · write-behind · `CDR2` crash-draft journal |
| `engine/` | `codedond` (lib + bin) | `codedon-api`, `codedon-model`, `codedon-storage` | loopback `/v1` HTTP transport · auth · lifecycle · single instance · CLI |

`model`, `api`, `storage` and `engine` are real; `core` is still its step-1 skeleton and gets its
registry, fs boundary, watcher and event bus in step 5. The engine crate is deliberately small in
surface: at step 4 it serves `GET /v1/health` and `POST /v1/shutdown` only — the workspace/file/event
routes need `codedon-core` (step 5), and a stubbed route would be a lie about what the daemon can do.
Storage is real, not a stub: the engine creates/migrates the database before publishing `engine.json`,
runs the crash-draft recovery scan at startup and performs the ordered flush → checkpoint → marker
shutdown.

The engine's own dependency direction is one of the DAG gate's rules: `codedond → codedon-api,
codedon-model, codedon-storage` only. It never depends on `codedon-core` until step 5 declares that
edge, `codedon-api` may never depend on the engine (a client must not link the server), and
`codedon-storage` may never depend on the wire contract or the engine.

### Storage boundary

`codedon-storage` confines every `rusqlite` type to its own modules: the engine sees typed writes
(`Write`), the `WriteHandle`, `Storage`, the draft journal and read-only inspections, never a
`Connection`. It is also where the single-writer lease lives structurally: exactly one writable
`Connection`, on a dedicated std thread, with the engine's kernel lock as the cross-process lease.

### The contract directory

`contract/v1/` lives at the repository root, not under `crates/`, because it is a product-level
artefact: it versions the wire contract that the engine (step 3), the Tauri shell (step 6) and
the MCP server (step 10) all speak. `cargo test -p codedon-api --test contract` is the gate.
Scaffold step 3 added the `POST /v1/shutdown` route to that contract (`schema_revision 2`).

## Arrives later — one step at a time

The remaining planned crates from §3.1 are **not** created here. Each appears with the scaffold
step or phase whose gate proves it, so that the tree never contains a crate that exists only to
satisfy the diagram:

- `codedon-storage` — step 4 (schema, migrations, journal) — **delivered**
- `codedon-document` — step 7
- `codedon-index`, `codedon-lsp` — step 8
- `codedon-terminal` + vendored `codedon-terminald` (`vendor/terminald/`) — step 9
- `codedon-agents`, `codedon-mcp` — step 10
- `codedon-receipt`, `codedon-computer`, `codedon-dap`, `codedon-platform`, `codedon-config` —
  the step whose gate requires them, otherwise phase 2 after step 10 (see §14).

`apps/codedon/` (the Tauri shell, step 6) is not part of this workspace.
