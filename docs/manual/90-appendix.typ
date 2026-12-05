#import "lib.typ": *

#heading[Appendices]

#include "appendix-keymap.typ"

#heading(level: 2)[Command-line reference]

#heading(level: 3)[`codedond`]

```text
codedond [--data-dir PATH] [--verbose] [serve]
codedond status [--json]
codedond stop [--wait SECONDS]
codedond doctor [--json]
codedond terminal <verb> ...
```

`serve` is the default. `status`/`doctor` read the data directory and discovery record; `stop` is an
authenticated HTTP shutdown. There is no pid signalling.

Engine exit codes:

| Code | Meaning |
| ---: | --- |
| 0 | clean shutdown / running / doctor passed |
| 1 | fatal (bad data dir, record/token, bind failure, stop failure) |
| 3 | no engine running for this data directory |
| 4 | engine answered but refused (bad token/contract mismatch) |
| 5 | doctor found a failed check |
| 20 | another engine owns the data directory |

#heading(level: 3)[`codedond terminal`]

```text
status
create  --argv <arg>... [--cwd PATH] [--workspace TAG] [--label TEXT] [--cols N --rows N]
split   <id> [--argv <arg>...] [--direction right|down]
list    [--json]
read    <id> [--scrollback] [--json]
send    <id> --text TEXT
send    <id> --ctrl-c
wait    <id> --for exit|idle|attention [--timeout SECONDS]
rename  <id> --label TEXT
focus   <id>
resize  <id> --cols N --rows N
close   <id> [--force]
transcript <id> [--out PATH] [--json]
```

Session verbs talk directly to `codedon-terminald` over its authenticated local socket; `rename` and
`focus` are engine presentation facts. Exit codes: 0 observed, 1 fatal, 2 usage, 3 no daemon/engine or
session not found, 4 refused/timeout. A `wait` timeout is `satisfied:false`/exit 4.

#heading(level: 2)[Environment variables]

| Variable | Scope | Meaning |
| --- | --- | --- |
| `CODEDON_DATA_DIR` | engine | override the engine data directory |
| `CODEDON_APP_DATA_DIR` | shell | override the mutable root (tests/portable installs) |
| `CODEDON_LIBRARY_ROOT` | engine | scrap-library root; unset means unconfigured |
| `CODEDON_ENGINE_BIN` | shell | explicit engine binary path |
| `CODEDON_TERMINALD_BIN` | shell/engine | explicit terminal daemon path |
| `CODEDON_TERMINAL_DATA_DIR` | terminal CLI | terminal daemon data directory |
| `CODEDON_TERMINAL_SOCKET` / `_TOKEN` | terminal CLI/child | daemon endpoint/token |
| `CODEDON_TERMINAL_SESSION` | child | session id for an injected terminal |
| `CODEDON_TERMINAL_CLI` | child | codedond executable for terminal control |
| `CODEDON_WORKSPACE` | child | workspace tag |
| `CODEDON_LOG` | shell/engine | tracing filter (`debug`, etc.) |
| `CODEDON_BUILD_COMMIT` | build | stamped commit shown in About |
| `CODEDON_COMPUTER_DRIVER` | engine | `fake`/`off` for tests/development |

CI/E2E-only variables (`CODEDON_E2E__`, `CODEDON_E2E_CALLS__`) are test transport hooks and are not a
user configuration surface.

#heading(level: 2)[Files and directories]

| Path | Purpose |
| --- | --- |
| `<root>/settings.json` | user settings (JSONC) |
| `<root>/keymap.json` | user keymap (JSONC) |
| `<root>/desktop.json` / webview storage | layout/session facts |
| `<root>/data/engine.json` | engine discovery record |
| `<root>/data/engine.token` | engine bearer token (*secret*) |
| `<root>/data/codedon.db` (+ WAL) | SQLite registry/jobs/sessions |
| `<root>/data/receipts/` | receipt docs/artifacts |
| `<root>/data/stages/` | stages, apply journal, backups |
| `<root>/data/jobs/` | job logs |
| `<root>/data/sessions/` | agent/terminal session records |
| `<root>/data/logs/` | engine logs |
| `<root>/runtime/<sha8>/` | staged sidecars |
| `<root>/bin/codedon-mcp[.exe]` | stable MCP binary path |
| `<root>/logs/` | shell logs |
| `<workspace>/.codedon/lsp.json` | workspace LSP layer |

#heading(level: 2)[Glossary]

#table(
  columns: (1.1fr, 3.3fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Term], [Meaning]),
  [ACP], [Agent Client Protocol: session/prompt/events/permission protocol used by codedon's agents.],
  [DAP], [Debug Adapter Protocol: the debugger's wire protocol, spoken to real adapters.],
  [LSP], [Language Server Protocol: language intelligence over JSON-RPC.],
  [MCP], [Model Context Protocol: the tool/resource surface exposed to agents.],
  [Receipt], [A signed, derived record of a claim and its evidence; not a chat log.],
  [DSSE], [Dead Simple Signing Envelope: the signed envelope format for receipt export.],
  [SVR], [A local signature/verification record used with receipts; no VSA is used.],
  [Stage], [A sandboxed copy of a workspace used for apply/discard; journaled and recoverable.],
  [Trust], [An explicit per-workspace authority grant required for mutations.],
  [Tier], [A capability/evidence level (document T1/T2/T3, evidence T1–T4, Inspect T0/T1/T2).],
  [PTY], [Pseudo-terminal: the OS primitive behind the terminal and agent sessions.],
  [UIA/AX], [Windows UI Automation / macOS Accessibility: the native accessibility trees Inspect uses.],
  [TCC], [macOS privacy permission system (Accessibility, Screen Recording).],
  [FTS5], [SQLite full-text search used by the code index.],
)

#heading(level: 2)[Current limits and known issues]

These limits are part of the product record, not a marketing caveat:

- Windows installers are unsigned; macOS packaging requires a macOS host and signing/notarization
  credentials for distribution.
- The app was not launched on macOS in this build; macOS CI compiles/lints/tests and the driver has a
  manual smoke gate.
- Real WebView2/WKWebView automation and real screen-reader runs are not executed on the build host;
  Chromium/WebKit Playwright are the proxies.
- Terminal fallback sessions are not durable and have no exact attention state; the daemon is the
  durable path. A per-session terminal token ACL waits on a terminald protocol patch.
- `lldb-dap` is detect-only (no standalone upstream artifact). Some adapters need manual installation.
- Large/exotic Git conflicts and `git am --skip`/interactive are typed refusals, not editors.
- macOS computer-use runtime requires TCC grants and a signed candidate for repeatable tests.
- Some performance budgets are host-dependent; the measured records and residuals are in
  `docs/gaps-perf.md`.

#heading(level: 2)[Version and contract reference]

At this edition:

- codedon *0.1.1*; manual edition 5 December 2026.
- Contract *v1*, schema revision *35*, *308* route templates, *698* golden cases.
- MCP *62 tools / 7 resources / 7 templates*.
- Root Rust workspace: *19* crates plus the Tauri shell and vendored terminal daemon.
