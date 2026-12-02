# crates/

This directory holds the Rust workspace members. The layout is the product's structure, not
tidiness: dependency direction is a hard rule enforced by `tools/check_dag.py` and by CI
(`docs/rebuild-core-architecture.md` §3.2, §3.4).

## Present at scaffold step 1

| directory | package | depends on (workspace) | responsibility |
| --- | --- | --- | --- |
| `model/` | `codedon-model` | — | ids · paths · workspace · file · diff · session · receipt types (no IO) |
| `api/` | `codedon-api` | `codedon-model` | `/v1` wire contracts + error codes + event envelope + TS binding export |
| `core/` | `codedon-core` | `codedon-model` | workspace registry · fs boundary · jobs · events · git · tasks |

All three are deliberately minimal at step 1: crate docs plus one tested function each. Step 2
gives `model` and `api` their real types and contract tests; step 5 gives `core` its registry,
fs boundary and event bus.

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
