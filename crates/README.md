# crates/

This directory holds the Rust workspace members. The layout is the product's structure, not
tidiness: dependency direction is a hard rule enforced by `tools/check_dag.py` and by CI
(`docs/rebuild-core-architecture.md` §3.2, §3.4).

## Present at scaffold step 2

| directory | package | depends on (workspace) | responsibility |
| --- | --- | --- | --- |
| `model/` | `codedon-model` | — | ids · paths · workspace · file · diff · session/receipt references · event envelope (no IO) |
| `api/` | `codedon-api` | `codedon-model` | `/v1` wire contracts + error codes + event/SSE types + contract/version gate |
| `core/` | `codedon-core` | `codedon-model` | workspace registry · fs boundary · jobs · events · git · tasks |

`model` and `api` are real at step 2: the model is the pure vocabulary (third-party deps exactly
`serde`, `serde_json`, `thiserror`, `uuid`) and the API is the `/v1` type set plus the
[`contract/v1/`](../contract/v1/README.md) golden gate. `core` is still its step-1 skeleton; it
gets its registry, fs boundary, watcher and event bus in step 5. Step 3 adds the engine binary
(`crates/engine/`, package `codedond`) — it is not created yet.

### The contract directory

`contract/v1/` lives at the repository root, not under `crates/`, because it is a product-level
artefact: it versions the wire contract that the engine (step 3), the Tauri shell (step 6) and
the MCP server (step 10) all speak. `cargo test -p codedon-api --test contract` is the gate.

## Arrives later — one step at a time

The remaining planned crates from §3.1 are **not** created here. Each appears with the scaffold
step or phase whose gate proves it, so that the tree never contains a crate that exists only to
satisfy the diagram:

- `codedon-storage` — step 4 (schema, migrations, journal)
- `codedond` (engine binary + lib) — step 3
- `codedon-document` — step 7
- `codedon-index`, `codedon-lsp` — step 8
- `codedon-terminal` + vendored `codedon-terminald` (`vendor/terminald/`) — step 9
- `codedon-agents`, `codedon-mcp` — step 10
- `codedon-receipt`, `codedon-computer`, `codedon-dap`, `codedon-platform`, `codedon-config` —
  the step whose gate requires them, otherwise phase 2 after step 10 (see §14).

`apps/codedon/` (the Tauri shell, step 6) is not part of this workspace.
