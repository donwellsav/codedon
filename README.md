# codedon

A desktop coding workstation and terminal-first agent IDE for **Windows and macOS**.

codedon pairs a fast Rust engine daemon with a Tauri/React shell: a CodeMirror editor, durable
terminal sessions, ACP agents, Git, LSP, DAP debugging, receipts, a parts library, projects, and a
native computer-use inspector. The shell owns the webview and OS integration; the engine owns files,
processes, storage, and every privileged operation.

![codedon](docs/evidence/ux/after-shell.png)

## What it is

- **A real local IDE.** Open a folder, edit with CodeMirror 6, save with encoding/EOL awareness,
  search and replace across the workspace, split the editor, use breadcrumbs, the minimap, and a
  full command palette.
- **A terminal-first agent workstation.** Launch detected agents into durable terminal sessions,
  review their changes hunk by hunk, queue prompts, answer permissions, resume sessions, and collect
  signed evidence of what happened.
- **A coding tool, not a dashboard.** Problems, Git, debug, jobs, workflows, receipts, library
  records, projects, and tools are all surfaces over the same engine API.
- **Inspect and drive desktop apps.** The Inspect surface lists windows, snapshots the accessibility
  tree, captures the window, performs semantic actions, and requires explicit consent for raw input.

## Feature map

| Area | What ships |
| --- | --- |
| Editor | CodeMirror 6, tabs + splits, breadcrumbs, outline, minimap, syntax highlighting, multi-cursor, IME, large-file tiers, save/conflict/merge decisions |
| Search | FTS content/symbol/path search, regex fallback, include/exclude globs, context lines, in-file replace and replace-in-files |
| Terminal | Vendor-built durable `codedon-terminald`, xterm.js panes, tabs/splits, launcher, agent tags, paste guard, restore, transcripts, in-process fallback, operator CLI; daemon RPCs are off the UI thread with a 10 s typed timeout |
| Agents | ACP v1 sessions, preset detection/launch, MCP config writer, inline selection drafts, durable editable plans with approve-to-run, per-session model/reasoning picker, parallel git-worktree sessions with conflict-safe merge, repo rules/skills and an MCP registry view, change verification objects linked to receipts, engine-mediated offline mode with an egress ledger, review/hunk accept/revert, queue/outbox, permissions, history/resume, adapter install, receipt bridge |
| Source control | Changes, per-line and hunk staging, commit, history graph with revision/path/date filters, commit-to-commit compare, blame-at-rev, branches, remotes, fetch/pull/push jobs, tags with a target selector, worktrees, durable submodule jobs, in-app merge/rebase/cherry-pick start and commit revert, merge-conflict editor |
| Debug | DAP sessions, launch/attach, compounds, breakpoints (conditions/logpoints/functions), exception filters, source pane, inline values, run-to-cursor, real adapters |
| LSP | Detection/pool, hover/completion/signature/definition/references/symbols, format, code actions, rename with preview/apply, semantic tokens, inlay hints, code lenses (run, debug as a cancellable durable job, update-test) |
| Work management | Durable jobs, workflows with gates and receipts, check runs, changes/stage apply, problems |
| Library | Read-only scrap library consumer: catalogue, records, snippets, context packs, extras indexes, repo scraper, licence-gated copies, deterministic reports/PDF |
| Projects | Projects, clones, scrapbooks, native repository indexing, build/rebuild/test, licence bundles |
| Evidence | receipt/2, DSSE/in-toto, minisign, SVR, git-notes attachment, local key store, verification |
| Computer use | Native Windows UIA + macOS AX driver, window screenshots, accessibility tree, semantic actions, consent tiers, audit log |
| Shell | Native menu, keymap editor, settings JSONC, command palette, quick open, MRU switcher, resizable chrome, dense/compact modes, accessible React Aria controls |

## Architecture

```text
apps/codedon (Tauri 2 + React 19 + Vite)
  webview .............. components + React Aria, no OS calls
  src/lib/api .......... typed command client, generated bindings, SSE
  src-tauri ............ window, menu, dialogs, engine supervisor, terminal host
        │ local loopback HTTP + SSE, bearer token
        ▼
codedond (Rust engine daemon)
  /v1 API .............. contract v1, schema revision 51
  core ................. workspace registry, confined fs, watcher, events, git
  storage .............. SQLite, migrations, crash drafts
  jobs/workflows ....... durable jobs, gates, checks, stage transactions
  index/LSP/DAP ........ search, language servers, debug adapters
  terminal proxy ....... codedon-terminald control and transcripts
  receipts ............. evidence model, signing, verification
  computer ............. UIA/AX desktop driver
```

The engine binds only to loopback, authenticates every mutating request with a per-run bearer token,
and never accepts a shell string: process operations are argv arrays through a guarded runner. The
webview never sees the token. Paths are confined through the same path algebra used by the API.

Shipped sidecars: `codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal`,
`codedon-crashmon`. On first launch the shell stages them into a content-addressed
`runtime/<sha8>/` directory and executes those copies.

## Repository layout

| Path | Contents |
| --- | --- |
| `apps/codedon` | React web UI and the Tauri shell (`src-tauri`) |
| `crates/` | 19-crate Rust workspace: engine, API, core, storage, document, git/jobs, index, LSP, DAP, agents, receipts, MCP, library, terminal, config, computer, OS verification |
| `vendor/terminald` | Vendored durable terminal daemon (standalone workspace) |
| `contract/v1` | Wire contract: route table, golden fixtures, version/digest, changelog |
| `docs/` | User/dev manuals, architecture, evidence records, parity and gap records |
| `tools/` | Gates, sidecar staging, installer verification, parity harness, release plumbing |
| `.github/workflows` | CI and release matrices (Windows, macOS) |

## Install

Windows installers are built from this tree:

- `apps/codedon/src-tauri/target/release/bundle/nsis/codedon_0.1.1_x64-setup.exe`
- `apps/codedon/src-tauri/target/release/bundle/msi/codedon_0.1.1_x64_en-US.msi`

They are **unsigned**; Windows SmartScreen may warn. The build record, sizes, hashes, sidecar hashes and
the macOS packaging path are in [`docs/build-installers.md`](docs/build-installers.md).

macOS packaging is configured in `.github/workflows/release.yml` and requires a macOS runner (or a
Mac with Xcode command-line tools). A DMG must be linked, bundled, signed/notarized and verified on
macOS; it cannot be produced on the Windows build host. The exact commands are in the same document.

## Build from source

Prerequisites: Rust 1.99.0 (pinned by `rust-toolchain.toml`), Node 26.13+ and pnpm 12.9+, WebView2 on
Windows. macOS needs Xcode command-line tools.

```powershell
# engine and Rust gates
cargo build --workspace --locked

# UI
cd apps/codedon
pnpm install
pnpm tauri dev        # real shell + engine

# production installers (Windows)
cd ../..
pwsh -NoProfile -File tools/stage-sidecars.ps1
cd apps/codedon
pnpm tauri build --bundles nsis --bundles msi --ci
```

The full developer workflow, crate rules, contract blessing, test matrix and packaging details are in
[`docs/DEVELOPER.md`](docs/DEVELOPER.md).

## Quality gates

At the current commit the project is gated by:

- `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
  `cargo fmt --all --check`
- `cargo deny check`, the AGPL licence-fixture gate, `tools/check_dag.py`, `tools/gen_third_party.py --check`
- `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm test`, `pnpm test:browser`, `pnpm build`
- Playwright Chromium + WebKit journeys with axe WCAG A/AA scans (`pnpm test:e2e`)
- `pwsh tools/parity.ps1` for the 35-surface parity artefact gate
- contract goldens (`cargo test -p codedon-api --test contract`), bindings drift
  (`pnpm bindings:check`), and shell capability/allowlist agreement

Current measured counts: **293 Chromium Playwright tests passed (1 skipped)**, **218 WebKit tests
passed (75 platform-skipped)**, **618 Vitest tests passed**, full Rust
workspace green, contract **v1 revision 51 / 331 route templates / 759 golden cases**, MCP
**62 tools / 7 resources / 7 templates**.

## Security model

- Loopback-only engine, bearer token held by the shell, never exposed to the webview.
- Engine-side argv-only process execution through a guarded runner; no shell interpolation.
- Paths confined to trusted workspace roots; VCS internals and secret-like files refused.
- Agents run with explicit permission cards and a recorded sandbox tier; network is open at every
  shipped tier and the UI says so.
- Computer use has T0 read-only, T1 semantic-action and T2 raw-input tiers; T2 requires per-call
  consent, refuses password managers/elevated targets/system shortcuts, and writes an audit record.
- Receipts record evidence and derived verdicts; signing is fail-closed without a trusted key.
- Permissive licences only (MIT/Apache-2.0/BSD/ISC/0BSD/Unlicense/CC0/BSL-1.0/Zlib/MPL-2.0); AGPL/GPL/FSL
  are rejected by the licence gate.

## Status and limits

The app is feature-complete for the current plan, including the full parity surface gate. Honest
limits at this commit:

- Windows installers are unsigned; no signed feed or notarized installer exists.
- The app has **not been launched on macOS** here; macOS CI compiles/lints/tests, and the packaging
  path is documented, but no DMG was produced or run.
- Real WebView2/WKWebView automation and real screen-reader runs are not executed on this host
  (Chromium/WebKit Playwright are the committed proxies). Exact blockers are in
  [`docs/parity/WEBVIEW-A11Y.md`](docs/parity/WEBVIEW-A11Y.md).
- A named set of follow-ups remains recorded in [`docs/PARITY-GAPS.md`](docs/PARITY-GAPS.md) and the
  per-area `docs/gaps-*.md` records (for example the terminald per-session token ACL, `git am --skip`,
  and very large merge-conflict sides).

## Documentation

- **User manual (illustrated PDF):** [`docs/codedon-manual.pdf`](docs/codedon-manual.pdf) — install,
  every surface, workflows, keyboard reference, data locations, operations, troubleshooting;
  source in [`docs/manual/manual.typ`](docs/manual/manual.typ).
- **Developer manual:** [`docs/DEVELOPER.md`](docs/DEVELOPER.md) — architecture, crate rules, adding
  routes/commands/features, contract blessing, tests, packaging, debugging.
- **Contract:** [`contract/v1/CHANGELOG.md`](contract/v1/CHANGELOG.md), `contract/v1/VERSION`,
  `contract/v1/golden/`.
- **MCP:** [`docs/mcp-server.md`](docs/mcp-server.md).
- **Installers:** [`docs/build-installers.md`](docs/build-installers.md).
- **UI design and measurements:** [`docs/ux-refinement.md`](docs/ux-refinement.md).
- **Parity evidence:** [`docs/parity/REPORT.md`](docs/parity/REPORT.md),
  [`docs/PARITY.md`](docs/PARITY.md).

## Licence

MIT OR Apache-2.0. Third-party notices are in [`THIRD_PARTY.md`](THIRD_PARTY.md),
[`docs/THIRD_PARTY-WEB.md`](docs/THIRD_PARTY-WEB.md), and [`LICENSES/`](LICENSES/).
