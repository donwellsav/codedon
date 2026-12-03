# crates/

This directory holds the Rust workspace members. The layout is the product's structure, not
tidiness: dependency direction is a hard rule enforced by `tools/check_dag.py` and by CI
(`docs/rebuild-core-architecture.md` §3.2, §3.4).

## Present at scaffold step 7

| directory | package | depends on (workspace) | responsibility |
| --- | --- | --- | --- |
| `model/` | `codedon-model` | — | ids · paths · workspace · file · diff · session/receipt references · event envelope/gap (no IO) |
| `api/` | `codedon-api` | `codedon-model` | `/v1` wire contracts + error codes + event/SSE/gap types + document types + contract/version gate |
| `core/` | `codedon-core` | `codedon-model` | workspace registry · confined fs boundary · watcher supervisor · event bus/SSE ring · secret classifier · document reads/windows/stamps · (step 5b) git/tasks |
| `document/` | `codedon-document` | `codedon-model` | positions (UTF‑16 ↔ bytes ↔ line/col) · EOL run map · encoding/BOM detect+decode+encode · save/conflict decision · three-way merge regions · large-file tiers (no IO) |
| `storage/` | `codedon-storage` | `codedon-model` | SQLite open/pragmas · hand-rolled migrations · write-behind · `CDR2` crash-draft journal |
| `agents/` | `codedon-agents` | `codedon-model`, `codedon-core` | ACP v1 client/session machine · queue/outbox · permission matrix · `fs/*` gate · event ring/JSONL · adapters · staged copy/probe · fake adapters |
| `receipt/` | `codedon-receipt` | `codedon-model` | receipt/1 model · derived verdict · admissibility · reason codes · in-toto/DSSE export · minisign (feature) |
| `mcp/` | `codedon-mcp` | `codedon-api`, `codedon-model`, `codedon-receipt` | dual-era MCP server · 21 tools (17 + terminal) · 3 resources + 4 templates · stdio binary · Streamable HTTP service |
| `mcp-host/` | `codedon-mcp-host` | `codedon-model`, `codedon-jobs` | the engine's MCP **client** (phase B5): the fmtmcp stdio sidecar over the jobs process guard, REA over a first-party hyper loopback backend for rmcp's streamable HTTP client, and the read-only tool policy |
| `computer/` | `codedon-computer` | — (leaf; Windows uses `windows`/`png`) | schema revision 22: the native permissive computer-use driver — window/app inventory, bounded UI Automation tree, window screenshot (PNG + SHA-256), semantic UIA actions, tier-T2 text/keys behind consent, typed safety refusals; a typed unsupported on non-Windows and a deterministic fake for tests |
| `engine/` | `codedond` (lib + bin) | `codedon-api`, `codedon-core`, `codedon-document`, `codedon-model`, `codedon-storage` | loopback `/v1` HTTP/SSE transport · auth · lifecycle · single instance · registry persistence · document sessions · CLI |

All six are real. The engine mounts the 21 contract routes (12 step‑5 routes + shutdown/trust + the six
step‑7 document routes); `codedon-core` owns their filesystem/watcher/event rules and the raw
document reads, `codedon-document` owns the position/encoding/EOL/save/merge rules, and the engine owns
the wire mapping, SQLite persistence, lifecycle, CLI and the bounded per-buffer session registry.
Storage is real, not a stub: the engine creates/migrates the database before publishing `engine.json`,
loads the registry rows into core, runs the crash-draft recovery scan at startup and performs the
ordered flush → checkpoint → marker shutdown.

The engine's own dependency direction is one of the DAG gate's rules: `codedond → codedon-api,
codedon-core, codedon-document, codedon-model, codedon-storage`. `codedon-core` and
`codedon-document` are **model-only** (`codedon-core` emits `RegistryCommand`s and `CoreError`;
`codedon-document` is a pure transformation library); `codedon-api` may never depend on the engine (a
client must not link the server); `codedon-storage` may never depend on the wire contract, core or the
engine; and `codedon-document` may never depend on core (it must stay testable without a filesystem).

### The core boundary

`codedon-core`'s public surface is small and typed: `Core` (registry + filesystem + replay + stats),
`CoreError`, the registry mirrors (`WorkspaceRecord`, `WorkspaceTrustRecord`, `RegistryCommand`),
the event bus (`EventBus`, `Frame`, `RingEntry`, `ReplayOutcome`) and the watcher stats. It never
names an `axum`, `codedon-api` or `codedon-storage` type, so the pure/IO boundary is visible in the
signature: filesystem methods are synchronous and the engine calls them from `spawn_blocking`.

### The storage boundary

`codedon-storage` confines every `rusqlite` type to its own modules: the engine sees typed writes
(`Write`), the `WriteHandle`, `Storage`, the draft journal, read-only inspections (including the
`ReadOnly::workspaces()` registry load) and never a `Connection`. It is also where the single-writer
lease lives structurally: exactly one writable `Connection`, on a dedicated std thread, with the
engine's kernel lock as the cross-process lease.

### The contract directory

`contract/v1/` lives at the repository root, not under `crates/`, because it is a product-level
artefact: it versions the wire contract that the engine (step 3), the Tauri shell (step 6) and
the MCP server (step 10) all speak. `cargo test -p codedon-api --test contract` is the gate.
Scaffold step 3 added `POST /v1/shutdown` (schema revision 2); step 5 added the revision-3 gap
types, the trust route, the additive file flags and `CoreHealth` (67 golden cases); step 7 added the
revision-4 document routes/types and three error codes (82 golden cases, 21 routes).

## Arrives later — one step at a time

The remaining planned crates from §3.1 are **not** created here. Each appears with the scaffold
step or phase whose gate proves it, so that the tree never contains a crate that exists only to
satisfy the diagram:

- `codedon-storage` — step 4 (schema, migrations, journal) — **delivered**
- `codedon-core` — step 5 (registry, fs boundary, watcher, events) — **delivered**; step 5b adds git + jobs
- `codedon-document` — step 7 (positions, encoding/EOL, save/conflict, merge, tiers) — **delivered**
- `codedon-index`, `codedon-lsp` — step 8
- `codedon-terminal` + vendored `codedon-terminald` (`vendor/terminald/`) — step 9 — **delivered**
- `codedon-agents`, `codedon-receipt`, `codedon-mcp` — step 10 — **crate layer delivered**; the
  engine routes and the agent panel are the open hand-off
  (`docs/scaffold-step10-evidence.md` §11)
- `codedon-platform` — the step whose gate requires it (see §14).
- `codedon-computer` — **delivered** (schema revision 22, `docs/computer-use-app.md`; Windows
  implemented, macOS typed unsupported); it is a leaf crate, so the DAG rule is `frozenset()`.

`apps/codedon/` (the Tauri shell, step 6) is not part of this workspace.
