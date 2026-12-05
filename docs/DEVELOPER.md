# codedon developer manual

This is the working manual for people changing codedon. It describes the actual layout and rules in
this repository, how to build/test it, and where a new feature must be wired. It is not a phase log;
those are in `docs/scaffold-*evidence.md` and `docs/gaps-*.md`.

---

## 1. Toolchain and quick start

| Tool | Version | Notes |
| --- | --- | --- |
| Rust | 1.99.0 | pinned by `rust-toolchain.toml`; declared MSRV 1.98 |
| Node | 26.13+ (`<27`) | `apps/codedon/package.json` engines |
| pnpm | 12.9.1 | `packageManager`; minimum release age is enabled |
| WebView2 | current | Windows runtime; not redistributed |
| macOS | Xcode CLT | needed for macOS builds/bundles |

```powershell
# Rust workspace
cargo build --workspace --locked
cargo test --workspace --locked

# UI
cd apps/codedon
pnpm install
pnpm dev                 # web UI only, no shell (status bar says "no shell")
pnpm tauri dev           # real shell + engine (HMR)
```

The fastest UI loop is `pnpm dev`; the fastest full loop is `pnpm tauri dev`. A web-only build never
fakes a desktop connection: the status bar and panels state that no shell/engine is present.

### Repository layout

```text
apps/codedon                 React 19 UI + Tauri 2 shell
  src/components             render-only React + React Aria
  src/lib/api                typed command client, generated bindings, SSE
  src/lib/model              framework-free view models/reducers
  src-tauri                  the only OS-facing layer
crates/                      19-crate Rust workspace (see §3)
vendor/terminald             vendored durable terminal daemon (own Cargo.lock)
contract/v1                  wire contract, goldens, version/digest, changelog
docs/                        manuals, architecture, evidence, gap ledgers
tools/                       gates, sidecar staging, parity, installers, release
fixtures/                    shared test data
```

`apps/codedon/src-tauri` is deliberately **excluded** from the root Cargo workspace: embedding the
web bundle at compile time would force a Node build for every Rust test. It depends only on
`codedon-api`/`codedon-model`, never on the engine. `vendor/terminald` is also standalone.

---

## 2. Process model

```text
Tauri shell (webview + Rust)
  ├─ spawns/supervises codedond (loopback HTTP + SSE, bearer token)
  ├─ hosts terminal panes (daemon client + in-process fallback)
  ├─ owns menu/settings/keymap/dialogs/notifications/updater/crash monitor
  └─ stages sidecars into <data root>/runtime/<sha8>/
codedond
  ├─ /v1 API (contract v1) + SSE
  ├─ SQLite storage, workspace registry, watcher, event bus
  ├─ jobs/workflows/checks/stages, git, terminal proxy
  ├─ index/LSP/DAP, agents/ACP, receipts, library, computer use
  └─ MCP server (stdio/HTTP) over the same routes
```

The engine is the security boundary. The webview holds no OS handles or token; the shell exposes
narrow typed commands. The engine only accepts argv arrays (never a shell string), confines paths,
and writes audit/evidence records for privileged actions.

---

## 3. Crates and dependency direction

All crates are in `crates/`; the Tauri shell is separate.

| Crate | Responsibility |
| --- | --- |
| `codedon-model` | ids, absolute/relative paths, workspace/file/diff/session/receipt vocabulary; no IO |
| `codedon-api` | `/v1` wire types, error codes, events, golden contract, TS bindings |
| `codedon-core` | registry, confined fs, watcher, event bus, secret classifier, git, tasks, stage |
| `codedon-document` | UTF-16/byte/line mapping, encoding/BOM/EOL, save/conflict, merge, tiers |
| `codedon-storage` | SQLite open/pragmas, hand-rolled migrations, write-behind, crash drafts |
| `codedon-jobs` | durable jobs, processes, logs, workflows/gates, checks |
| `codedon-index` | walker, FTS5 code index, tree-sitter symbols, ranking |
| `codedon-lsp` | JSON-RPC framing, server registry/pool, diagnostics, edit preview/apply |
| `codedon-dap` | DAP framing/types, adapter registry, session state machine |
| `codedon-terminal` | terminal daemon client, protocol, layout/restore, transcripts, control env |
| `codedon-agents` | ACP v1 client, session machine, queue, permissions, adapters, sandbox |
| `codedon-receipt` | receipt/1 model, derived verdict, in-toto/DSSE, minisign |
| `codedon-mcp` | MCP server (tools/resources/templates), stdio + Streamable HTTP |
| `codedon-mcp-host` | engine-side MCP clients: fmtmcp sidecar, REA loopback |
| `codedon-library` | read-only scrap-library consumer, reports, PDF, repo scraper |
| `codedon-config` | settings/keymap/command vocabulary, schema, atomic writes |
| `codedon-computer` | native UIA/AX computer-use driver, safety tiers |
| `codedon-osverify` | WinVerifyTrust/SecStaticCode FFI for updater artifacts (unsafe confined) |
| `codedond` | engine daemon, `/v1` HTTP/SSE, CLI, lifecycle, composition root |

Dependency direction is enforced by `tools/check_dag.py` and CI: dependencies point downward toward
`model/core`; `api` never depends on the engine, storage never depends on the wire contract, and the
shell never depends on the server. `codedon-library` and `codedon-mcp-host` are leaf consumers.

A new crate must have a gate or a real consumer; do not add a crate just to match a diagram.

---

## 4. App layering rules

```text
src/components/**   render only. React + React Aria. No @tauri-apps/api, invoke, fetch, DOM storage.
src/lib/api/**      the only @tauri-apps/api importer (transport.ts). Typed command client,
                    generated bindings, SSE subscription.
src/lib/model/**    framework-free logic: no React, no DOM, no window. Unit-tested with Vitest.
src-tauri/**        the only OS-facing layer: engine supervisor/token, menus, dialogs,
                    notifications, updater, crash monitor, terminal host, typed commands.
```

Boundary rules are lint-enforced. A component asks the model/controller for an action; the model
calls the typed command client; the shell command calls the engine. Never let a component import
Tauri directly.

### Adding a UI command (five edits + regeneration)

1. `#[tauri::command]` handler in `src-tauri/src/commands/<domain>.rs`.
2. Name in `src-tauri/src/commands/allowlist.rs`.
3. Path in `src-tauri/src/commands/mod.rs` (`codedon_commands!`).
4. Metadata test entry in `src-tauri/tests/bindings.rs`.
5. Wrapper + types in `src/lib/api/commands.ts`.

Then:

```powershell
cd apps/codedon
pnpm bindings:export
pnpm bindings:check          # pass only with generated files committed
```

The shell capability file (`capabilities/main.json`) must grant exactly the allowlist; the bindings
test fails if any of capability, allowlist, registry and `commands.json` disagree.

---

## 5. Contract workflow

The wire contract lives at `contract/v1/`.

- `VERSION` holds `contract`, `version`, `schema_revision`, `schema_digest`.
- `golden/` holds one golden JSON per wire type/route set; `Routes.json` is the route table.
- `schema.json` is the blessed manifest.
- `CHANGELOG.md` records each schema revision.
- `crates/api/src/contract.rs` holds `SCHEMA_REVISION` and the `#[test]` contract gate.

Rules:

1. Add/modify `codedon-api` types/routes/errors.
2. Update fixtures (`crates/api/tests/support/fixtures.rs`) and expected golden/case counts.
3. Bump `SCHEMA_REVISION`; bless:

```powershell
cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
```

4. Copy the printed digest into `contract/v1/VERSION`; add a CHANGELOG section.
5. Update the engine route-count/revision guard (`crates/engine/tests/core.rs`) when routes change.
6. Regenerate TypeScript bindings: `pnpm bindings:export`; commit them.
7. Run the contract gate: `cargo test -p codedon-api --test contract`.

The bless test is ignored by default; CI runs the normal gate and rejects stale goldens. Never
hand-edit the digest; never leave `SCHEMA_REVISION`, `VERSION`, and the goldens out of sync.

### Adding an engine route

1. Add the request/response types in `crates/api/src/<domain>.rs` and the error variants.
2. Mount the handler in `crates/engine/src/http/<domain>.rs` and register it in `http/mod.rs`.
3. Enforce auth/state/trust/path rules in the handler or the service.
4. Add route tests under `crates/engine/tests/` against the real binary; add unit tests for pure
   logic.
5. Update contract fixtures/goldens/bless, route guard, and TS bindings.
6. If the route mutates user state, write an audit record and publish the relevant event.

### Adding a migration

Migrations are hand-rolled in `crates/storage`. Append a new numbered migration; never edit an
applied one. Add a startup test that opens an old database and a fresh one. The engine runs
migrations before publishing `engine.json`; startup recovery runs before `ready`.

### Adding a setting / command / keybinding

- Settings: add the row to `codedon-config` catalog + schema; provide a typed getter/setter path in
  the shell; add a Settings UI row and persistence test.
- Commands: add the id/category/description to `codedon-config`'s command vocabulary and TS
  `commands.ts`; ensure `commandsRuntime` executes it and the keymap coverage test passes.
- Keybindings: add the default to `crates/config/src/keymap.rs`; regenerate
  `contract/default-keymap.json`, `commands.json` and `b6DefaultKeymap.ts`; run the conflict/coverage
  tests. `Settings → Keys` is the editor for users.

### Adding an MCP tool

- Prefer a thin tool that calls an existing `/v1` route; no duplicate business logic.
- Add the declaration in `crates/mcp/src/server.rs`, update the expected counts/version
  (`codedon-mcp/N`), and add a real stdio round-trip test (fake engine or real engine).
- Update `docs/mcp-server.md`, the tool-count assertions and the MCP verify test.
- Destructive tools require explicit confirmation arguments; terminal tools are argv-only/trust-gated.

### Adding LSP / DAP capability

- LSP: add the client capability, type in `codedon-lsp`, engine projection, contract route if it
  crosses the wire, UI surface and fake-matrix test; run against a real server as an opt-in test.
- DAP: add the adapter shape in `contract/dap/shapes.json`, client handling in `codedon-dap`, engine
  mapping/session handling, fake-matrix case, and real-adapter opt-in test where available.

---

## 6. Data and lifecycle

| Data | Path |
| --- | --- |
| Mutable root | `%LOCALAPPDATA%\dev.codedon.desktop` / `~/Library/Application Support/dev.codedon.desktop` |
| Engine data | `<root>/data` |
| Engine record/token | `<root>/data/engine.json`, `engine.token` |
| SQLite | `<root>/data/codedon.db` (plus WAL) |
| Receipts | `<root>/data/receipts` |
| Stage dirs | `<root>/data/stages` |
| Job logs | `<root>/data/jobs` |
| Settings/keymap | `<root>/settings.json`, `<root>/keymap.json` |
| Shell logs | `<root>/logs` |
| Runtime sidecars | `<root>/runtime/<sha8>` |

`CODEDON_DATA_DIR` overrides engine data; `CODEDON_APP_DATA_DIR` overrides the mutable root. The shell
stages release sidecars into the runtime directory and executes those copies, never the installer's
copy. The MCP server is also installed at a stable `<root>/bin/codedon-mcp` path because agent configs
reference it.

Engine lifecycle: acquire single-instance lock → open/migrate storage → recover drafts → reconcile
orphans/jobs/stages → bind loopback → publish `engine.json` → ready. Shutdown: stop accepting → settle
jobs → flush/checkpoint/marker → release lock. `codedond status|stop|doctor` operate on the data
directory and never signal by pid.

---

## 7. Testing

### Rust

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python tools/check_dag.py
python tools/gen_third_party.py --check
pwsh -NoProfile -File tools/check-licence-gate.ps1
```

Use `CARGO_BUILD_JOBS=1` or `-j2` on memory-constrained Windows hosts. The shell workspace tests:

```powershell
cd apps/codedon/src-tauri
cargo test --features custom-protocol -- --test-threads=1
cargo clippy --all-targets --features custom-protocol -- -D warnings
```

Some tests are deliberately `#[ignore]`d opt-in gates (real language servers, real DAP adapters, real
terminal daemon, network installs). Their exact runner is in the test file and the relevant `gaps-*.md`.

### UI

```powershell
cd apps/codedon
pnpm typecheck
pnpm lint
pnpm fmt:check
pnpm test               # Vitest view-models/components
pnpm test:browser       # CM6 browser tests (Chromium+WebKit)
pnpm build
pnpm test:e2e           # Playwright production build, Chromium+WebKit
```

Playwright is the UI evidence layer: it drives the production build with the command layer injected
through the E2E bridge. It is not the real WebView2/WKWebView; that limitation is recorded in
`docs/parity/WEBVIEW-A11Y.md`. Captures and aria snapshots live under `docs/evidence/`.

### Parity harness

```powershell
pwsh -NoProfile -File tools/parity.ps1
pwsh -NoProfile -File tools/parity.ps1 -SkipRun   # verify artifacts only
```

The harness requires 35/35 mapped captures to exist and be non-blank, and writes
`docs/parity/manifest.json` + `docs/parity/REPORT.md`.

### Test doubles

- `codedon-fake-engine` (shell) simulates the engine for supervisor tests.
- `codedon-fake-lsp` / `codedon-fake-dap` are real wire doubles for deterministic matrices.
- The E2E bridge (`apps/codedon/e2e/bridge.ts`) implements the typed command layer and records calls.
- The computer-use driver has a deterministic fake mode (`CODEDON_COMPUTER_DRIVER=fake`).

---

## 8. CI and gates

`.github/workflows/ci.yml` runs the Windows/macOS matrices; `.github/workflows/release.yml` builds
installers/DMGs. The important CI properties:

- root Rust fmt/clippy/test/deny, DAG, third-party and licence gates;
- shell Rust tests and binding/allowlist agreement;
- UI typecheck/lint/fmt/Vitest/browser/Playwright;
- contract goldens and bindings drift;
- parity harness on Windows and macOS;
- packaging on tags (installer/DMG verification).

A change is not complete because it compiles. The relevant gate must be run and its evidence recorded
in the PR/commit description; a known failure is a blocker unless it is a named, pre-existing
environmental limitation with a reproducible record.

---

## 9. Packaging and installers

Windows:

```powershell
pwsh -NoProfile -File tools/stage-sidecars.ps1
cd apps/codedon
pnpm tauri build --bundles nsis --bundles msi --ci
```

Outputs under `apps/codedon/src-tauri/target/release/bundle/{nsis,msi}`. The five sidecars
(`codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal`, `codedon-crashmon`) are staged
with target-triple suffixes and hashes. The installer is unsigned unless signing credentials are
provided.

macOS: build on macOS (or the release workflow). `tools/stage-sidecars.ps1 -Triple
universal-apple-darwin` builds universal sidecars with `lipo`; then:

```bash
pnpm tauri build --target universal-apple-darwin --bundles app,dmg --ci \
  --config src-tauri/tauri.release.conf.json
```

A DMG requires macOS `hdiutil`/codesign and notarization for distribution. See
[`build-installers.md`](build-installers.md) and [`DISTRIBUTION.md`](DISTRIBUTION.md).

Runtime staging: the shell copies sidecars into `<root>/runtime/<sha8>` and spawns those copies; the
installer's sidecar copies are replaced on upgrade. The MCP server is copied to the stable
`<root>/bin` path. Never execute an installer-tree sidecar directly from product code.

---

## 10. Debugging

| Problem | Tool |
| --- | --- |
| engine not starting | `codedond doctor`, `codedond status`, About/Diagnostics, `<root>/logs` |
| HTTP/API mismatch | `/v1/health`, contract test, `codedond --verbose` |
| UI commands not reaching engine | browser console, E2E bridge call log, shell logs |
| Tauri capabilities | `src-tauri/tests/bindings.rs`, `capabilities/main.json` |
| LSP issues | fake matrix first, then real server opt-in test; Settings → Language servers logging |
| DAP issues | fake matrix, then adapter install/real test; Debug console/log |
| terminal issues | daemon status, fallback banner, `codedond terminal status/list`, shell logs |
| job/stage stuck | `GET /v1/jobs/*`, stage journal, `docs/gaps-apply-recovery.md` |
| build artifacts missing | `pnpm build` before `cargo build --features custom-protocol` |

The engine token is a secret. Do not copy it into logs, issues, screenshots, or test fixtures.

---

## 11. Engineering conventions

- **Permissive licences only**: MIT, Apache-2.0, BSD, ISC, 0BSD, Unlicense, CC0, BSL-1.0, Zlib,
  MPL-2.0. AGPL/GPL/FSL are rejected by `deny.toml` and the licence gate. Do not add a dependency
  without updating `THIRD_PARTY.md`/`THIRD_PARTY-WEB.md`.
- **No console windows on Windows.** Every product child process goes through `codedon_core::process::hide_console` / `hide_console_tokio` (or the shell's `no_window` helpers). A new `Command::new` without one is a defect; jobs/Git/LSP/DAP/agents/tools/sidecars all use `CREATE_NO_WINDOW`.
- **No shell strings in product code.** Process execution is argv-only through the guarded runner.
- **No `unsafe`** outside `codedon-osverify` (and the explicitly documented platform blocks in
  `codedon-computer`); every block needs a `SAFETY` comment.
- **No fake success.** If a capability is unavailable, return a typed refusal/error with a reason.
  UI surfaces state "unavailable"/"not run" rather than inventing data.
- **Evidence:** contract goldens, real-binary route tests, Playwright captures, and receipts for
  user-visible actions. The parity harness is the no-cut gate.
- **Error codes are a closed vocabulary** in `codedon-api`; reuse or add deliberately, never emit
  ad-hoc strings.
- **Generated files are committed**: TS bindings, keymap/command artifacts, THIRD_PARTY tables.
  Run the generator and commit the diff.
- **No edits to applied migrations**; append.

---

## 12. Performance

Measured budgets and results live in `docs/gaps-perf.md` and the phase evidence. The major ones:

- stage copy/apply: all-or-nothing with a journal; apply stays under the 2 s budget on the measured
  host after the pre-image and kernel-copy work.
- log tail: warm route p95 ~4 ms; first open pays the cold seek.
- index/search: measured p95s in step-8 evidence.
- 50k-line editor perf gate is part of Playwright; a failure prints open/keystroke/scroll numbers.

Use the `perf` profile for perf smokes:

```powershell
cargo test --profile perf -p codedon-core perf_stage_copy_and_apply -- --ignored --nocapture
```

---

## 13. Current gaps and ownership

The open ledger is [`PARITY-GAPS.md`](PARITY-GAPS.md); per-area records are `docs/gaps-*.md`. Notable
current items:

- terminald per-session token ACL (needs a protocol patch; current token is per-daemon-start).
- some Git conflict cases (`git am --skip`, large sides, exotic states) are typed refusals.
- macOS computer-use runtime requires TCC and a signed candidate; the manual gate is not automated.
- real WebView2/WKWebView and screen-reader runs are not executed here.
- release artifacts are unsigned and macOS packaging must run on macOS.

Do not close a gap in prose; close it with a test/gate and update the ledger.

---

## 14. Change checklist

```text
[ ] feature behavior implemented in the correct layer
[ ] engine route/service rules + audit/event where mutating
[ ] contract updated + blessed + TS bindings exported
[ ] route guard + fixtures + real-binary test
[ ] shell allowlist/capability/registry/bindings test
[ ] UI: components call model/client only; keyboard + aria/axe
[ ] tests: unit, route, browser/Playwright, capture if user-visible
[ ] docs: manual/gap ledger/README if behavior changed
[ ] gates: fmt, clippy, workspace test, deny, DAG, licence, UI, parity
[ ] commit message names the user-visible change and evidence
```

Current reference numbers (update when they change): **contract v1 revision 35, 308 route
templates, 698 golden cases; 62 MCP tools / 7 resources / 7 templates; 19 root workspace crates
plus the Tauri shell and vendored terminald.**
