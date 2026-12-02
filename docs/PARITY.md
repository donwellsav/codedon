# Parity: what the old codedon had, and where it lands in the rebuild

*2026-12-02. The rebuild is not a reduction. The old product is preserved at `../scraplibrary` and stays
runnable until the new app passes this parity list. This document exists so no surface disappears
silently — the failure mode of the old version was not that it was too big; it was that scopes were cut
without a record.*

## Current state (honest)

The new repo is at **scaffold step 2 of 10**: a Rust workspace; `codedon-model` (typed ids, path
algebra, file/diff/workspace types, event envelope) and `codedon-api` (`/v1` contracts, error
vocabulary, route table) are real, with the `contract/v1/` golden gate; the licence, DAG, MSRV
and CI gates are wired. There is **no UI, engine, editor or terminal** in it yet. That is a
foundation, not a smaller product; the old app remains the working product at
`D:\ai projects\storytold\scraplibrary` (head `6e54f520`, 14,032 tracked files, 35 asserted `ide-*`
captures, 1,631 desktop tests, 655 engine tests).

The rebuild replaces the **foundation**, then re-lands every old surface on it. The parity gate is:
**all 35 captures ported and asserted, the engine capability list covered, and the library features
still reachable** — before the new app is called codedon.

## Old UI surfaces → rebuild target

Every old capture is a surface that must exist in the new app. `Step` refers to the ten scaffold steps in
`rebuild-core-architecture.md §14`; `Phase B` means a scheduled post-core phase listed below.

| old surface (`docs/img/ide-*.png`) | what it is | rebuild target |
| --- | --- | --- |
| `home` | welcome / recent workspaces | app shell (Step 6) |
| `projects` | project/workspace list, create/open | `codedon-core` workspaces + shell (Steps 5–6) |
| `explorer` | file tree, context actions | `codedon-core` fs + shell tree (Steps 5–6) |
| `library`, `record` | scrap library browser, record detail, evidence | Phase B1 (`codedon-library` consumer crate; not in core) |
| `search`, `quickopen` | content search, quick open | `codedon-index` (Step 8) + shell |
| `scm` | Git status, diff, stage/unstage, commit, log | `codedon-core` git + shell (Steps 5–6; diff via CM6 merge view) |
| `debug` | DAP breakpoints, stack, variables, console | `codedon-dap` (Step 8) + Debug panel |
| `panel-output`, `panel-problems`, `panel-terminal` | bottom panel tabs | shell (Step 6), terminal (Step 9) |
| `agents`, `agent-queue` | ACP chat, tool cards, permissions, queue/outbox, sandbox | `codedon-agents` (Step 10) + Phase B3 (sandbox/staged workspace) |
| `terminal-agents`, `terminal-launcher` | agent/TUI launcher, status, resume | terminal (Step 9) + `codedon-agents` detection (Step 10) |
| `terminal-paste-guard`, `terminal-inbox`, `terminal-live`, `terminal-restore`, `terminal-restore-scrollback`, `terminal-side-tabs` | paste guard, needs-you inbox, reattach, restore, side tabs | `codedon-terminal` + `terminald` (Step 9); inbox model |
| `receipts`, `receipt-detail`, `receipt-fail` | receipt list/detail/failure, evidence, verdicts | receipt *reference* types in `codedon-model` (Step 2, vocab only: `ReceiptId`, `ReceiptRef`, the five verdict names); `codedon-receipt` (schema + verdict engine, its own step/phase) + Phase B2 UI |
| `menu`, `palette`, `tab-menu`, `split` | menu bar, command palette, tab menu, split panes | shell (Step 6) |
| `settings`, `settings-search`, `settings-about` | settings, search, about/update | `codedon-config` (Step 4) + shell (Step 6) |
| `highlights` | syntax highlighting | CodeMirror 6 (Step 7) |
| `bulk-rename` | batch rename with validation/plan | files/rename model (Step 5/8) |
| `tools` | tool integrations / task runner | Phase B5 |

## Old engine/app capabilities → rebuild target

| old capability | evidence | rebuild target |
| --- | --- | --- |
| 173 routes: health, workspaces, files, git, search, LSP, DAP, jobs, receipts, ACP, sandbox, MCP | `rust-engine.md`; 655 tests | `codedond` Steps 3–5/8/10; route parity tested by contracts |
| ACP sessions: prompt, events, permissions, cancel/restart, history, resume, diff/apply, queue/outbox, sandbox staging | 44 integration tests; queue tests | `codedon-agents` Step 10 + Phase B3 |
| Terminal daemon: durable PTYs, snapshots, reattach, recording, multi-client | 26 tests; 47-check survive proof | vendored `terminald` Step 9 |
| Terminal agent UX: status, resume, restore, inbox, control API/MCP tools | 40 + 50 tests; captures | `codedon-terminal`/`codedon-agents` Steps 9–10 |
| Receipts: receipt/1 schema, verdict engine, in-toto export, CLI exit codes | 23 unit + 15 integration | `codedon-receipt` (pure, port as-is) |
| Jobs/workflows: durable jobs, step logs, workflow receipt, cancel/caps | 44 tests | Phase B3 (`codedon-jobs`) |
| Search/index: FTS5, symbol extraction, repo tools | engine tests | Step 8 |
| LSP/DAP: registry, config, edit safety, hover/completion/rename | 54 tests | Steps 8 |
| Sandbox: staged copy, fs confinement, probes, apply/discard | engine + UI tests | Phase B3 |
| Library: 322 entries, PDF report, MCP library tools, records, projects, tools | catalog/claims | Phase B1/B5 (consumer crate; never in core) |
| MCP: dual-era server, 21 tools/5 resources/4 templates | round-trip tests | `codedon-mcp` Step 10; counts re-derived |
| Accessibility: AccessKit tree, probes, WCAG intent | 1,631 desktop tests, a11y docs | web UI a11y (Playwright/axe + NVDA/VoiceOver) Step 6/7 |
| Packaging: MSI 1.1.0, installer tests, signing plan | installer docs | Phase B7 (NSIS/MSI + notarized DMG) |
| 35 asserted captures | `tools/assert-ui.ps1` matrix | ported Playwright snapshots + pixel/aria checks; parity gate |

## Post-core phases (so the last third is not dropped)

The ten scaffold steps deliver the **IDE foundation**. These phases deliver the **old product surface**;
they are scheduled, not "later maybe":

- **B1 — Library and records.** `codedon-library` consumer crate, `/v1/library` routes, record view,
  PDF/report generation, MCP library tools. The old 322-entry data stays in `scraplibrary` and is read
  from there; the core stays library-free.
- **B2 — Receipts UI.** List/detail/fail surfaces, export, dispatch/collect, commit attachment.
- **B3 — Workflows, jobs and sandbox.** Durable jobs, workflow runs/gates, staged workspaces, probes,
  apply/discard.
- **B4 — Debugger.** DAP UI parity: breakpoints, stack, scopes, console, evaluate.
- **B5 — Tools and recipes.** Task runner, tool integrations, recipe execution.
- **B6 — Settings/search/quick-open polish.** Settings search, keymap editor, quick open ranking.
- **B7 — Packaging and update.** NSIS/MSI, notarized DMG, signed updater, first-run permissions.

## What is explicitly *not* being carried over

These are decisions, not omissions; each is recorded with a reason:

- **Multi-tenant token/quota layer** from the old engine: half-applied, 12 route families returned `501`.
  Replaced by single-user, N-workspace; tenancy is a workspace id, not an auth system.
- **GPUI shell and its 6,127 KB of Rust views**: replaced by Tauri + web UI; the old code remains in
  `scraplibrary` as reference.
- **Python engine/worker**: the old engine had already retired it; the rebuild starts with none.
- **Orca PowerShell computer-use runtime**: rejected after the AMSI/Defender false positive; native Rust
  driver is the plan.
- **Cua Driver as base**: its repo ships AGPL/FSL components; audit-gated candidate only, not a base.

## The no-cut gate

Before the new app replaces the old one:

1. All 35 old surfaces have a new capture and assertion (Playwright aria + pixel/model).
2. Every capability row above has a passing contract or integration test.
3. The library remains fully reachable (B1) and the old data reads without migration loss.
4. Windows and macOS both pass the full matrix; neither is `continue-on-error`.
5. A written diff of anything still missing, with the reason — not a silent cut.

Until then, the old app is the product and the new repo is the rebuild.
