# PARITY-GAPS — full old-codedon parity audit of the rebuild

*Audit date: 2026-12-02. Auditor: parity-audit (read-only audit; no production code changed).*

- **Old product (authoritative, running):** `D:\ai projects\storytold\scraplibrary`, docs `gpui.md`, `agents.md`,
  `terminald.md`, `terminal-control.md`, `rust-engine.md`, the 35 `docs/img/ide-*.png` captures, and the
  35-entry matrix in `tools/assert-ui.ps1:1431-1449`.
- **New build audited:** `D:\ai projects\storytold\codedon` at commit `5342127` (phase B6), contract
  `v1` schema revision **13** (`contract/v1/VERSION`), 157 route templates
  (`contract/v1/golden/Routes.json`).
- **Working-tree caveat:** at audit time `git status` showed `Cargo.lock`, `Cargo.toml`,
  `tools/check_dag.py` modified and an untracked `crates/osverify/` (concurrent work, not part of
  B1–B6 evidence). Nothing here evaluates that tree; every new-status claim below is grounded in a
  committed file or a committed evidence document.
- **Gap update 2026-12-03 (after B8.10):** the tree is now at **contract schema revision 25 with
  259 route templates**; the API-family gaps below are closed by
  [`gaps-api-families.md`](gaps-api-families.md) (`/v1/status`, `/v1/engine`, `/v1/overview`,
  `/v1/help` + `/v1/help/{topic}`, `/v1/connect`, `/v1/watch` and the Help activity). The
  historical audit text that follows is kept as the record of what was missing then.

This document answers the question PARITY.md asks but does not yet answer: **is the rebuild a
replacement?** It is not. The rebuild is a strong new engine and a partial IDE; **13 of the 35 old
capture surfaces are implemented, 9 are partial, 13 are missing**, and **no committed capture
artifacts exist for any of them** (Playwright saves screenshots only on failure). Details, evidence and
the proposed B8 packages are below.

---

> **Update 2026-12-02 (phase B8.3–B8.6 landed):** matrix rows 3, 6, 13, 20, 21, 25 and 26 are now
> implemented (row 25 with the documented minimap drop), and package rows B8.3–B8.6 are LANDED.
> Evidence: `docs/scaffold-b8.3-b8.6-evidence.md` (contract revision 16, 34/34 Playwright tests in
> Chromium + WebKit, seven committed captures, measured budgets). The counts in the paragraph below are
> the original audit's and are intentionally not rewritten.
>
> **Update 2026-12-03 (phase B8.7 landed):** matrix rows 2 and 5 are now implemented, the projects /
> repos-clones / scrapbooks families are served at contract revision 17 (27 new route templates,
> 178 → 205 for the phase; the integrated tree after the B8.5b/B4b/search round is 228 at
> revision 19), and package B8.7 is
> LANDED with two committed captures. Evidence:
> `docs/scaffold-b8.7-evidence.md` (4/4 real-binary engine tests, 6/6 Playwright in each browser with
> axe 0, 10/10 Vitest, `docs/evidence/b8.7/{ide-projects,ide-record}.png`, MCP 32 → 37 tools).
> The one dated refusal is `GET /v1/scrapbooks/{id}/report.pdf` (501 `report_pdf_unavailable`, no PDF
> renderer; Markdown + deterministic zip are served). Remaining from this package: the repo-scraper
> phase owner (no `reposcrap` worker is shipped; the scrapbook is a native catalogue) and the
> `ide-home` starter cards/intent→project flow (row 1, owned B8.10).
>
> **Update 2026-12-03 (phase B8.10 landed — the parity evidence harness):** the 35-capture gate is
> now **green as an artefact gate**. `docs/evidence/parity/` holds 35 committed Chromium captures and
> 35 committed aria snapshots (one per old `scraplibrary/docs/img/ide-*.png`), mapped old→new with
> the asserting spec in `docs/parity/old-captures.json`; the table is `docs/parity/REPORT.md`
> (**35/35**). `tools/parity.ps1` runs the capture suite and exits 0 only when all 35 exist,
> are non-blank (> 2 KiB) and have their aria snapshot; a new CI job runs it on `windows-2025` and
> `macos-14` and uploads the artefacts. `ide-menu` is native-only and is captured as the in-app
> menu model (Settings → Keys), documented in the report. The build-phase chip was removed from the
> status bar; the old dead `TerminalPanel.tsx` no longer exists (deleted by B8.2; a repo-wide grep
> finds no code reference). **Still `[NOT RUN]` by design and recorded with exact blockers
> (`docs/parity/WEBVIEW-A11Y.md`):** real-webview WDIO automation (no tauri-driver/msedgedriver/WDIO
> on this host; and a non-release-overlay shell build currently exits on the updater plugin config —
> a real B7 defect found while attempting the smoke) and the real screen-reader pass (no NVDA on this
> host; VoiceOver needs macOS). These are the remaining gate-4 items, not silent omissions.
>
> > **Update 2026-12-03 (phase B8.11 landed — home/search depth + the MRU tab switcher):** matrix rows
> 1 and 6 are now **implemented**. `ide-home` gained the real receipts strip (`receipt_create` +
> `receipt_verify`, rows are the engine's verdicts), "Start from the library" starter cards derived
> from `library_status`/`library_search`, clone-repository (`clone_create`), open-library, and an
> intent→project Start flow that scaffolds, vendors or registers+scaffolds a sample workspace and
> opens it; `ide-search` gained an **exclude glob** (content and path search), a **bounded regex
> content fallback** (a scanned file set — never fake FTS), **context lines**, an explicit result
> count, and the matching engine/contract fields (combined contract revision 19). The global **MRU
> tab switcher** now exists: `Ctrl+Tab`/`Ctrl+Shift+Tab` cycle in use order with a visible listbox,
> a persisted `codedon:tab-mru/v1` order and default bindings (the settings/keymap row's "no tab MRU
> switcher" gap is closed). Evidence: `docs/gaps-home-search.md` — engine `cargo test -p
> codedon-index` 55+10 passed, the real-binary route test passed, Playwright
> `e2e/gaps.home-search.spec.ts` 9/9 in Chromium **and** WebKit (axe 0, aria/keyboard), new captures
> `docs/evidence/b8.11/ide-start*` + `ide-tab-switcher`, refreshed `ide-home` and `ide-search`
> captures. Honest remainder: real-webview `Ctrl+Tab` delivery is still `[NOT RUN]` with the rest of
> gate 4 (`docs/parity/WEBVIEW-A11Y.md`), the regex scan is budget-reported not indexed, and MRU
> order is webview-persisted (the split/terminal-layout precedent). The concurrent B4b/B8.5b
> DAP/LSP-half failures in `shell.spec.ts`/the Vitest command-client drift test are not B8.11's.
>
> **Update 2026-12-03 (workflow→receipt evidence landed):** the one honest remainder of the
> Workflows row is **closed** — a workflow run can cite its own executed steps as B2 evidence.
> The evidence vocabulary gains the imported source `workflow`, tiered by executor: T2 for a
> command/tool/check the codedon engine spawned and observed (its exit code, job log SHA-256 or the
> check parser's output digest, artifact digests), T3 for a product `route`/`notify` action.
> `receipt.seal` with no explicit `evidence` auto-collects the run's succeeded steps through the
> real B2 store (explicit evidence still merges; the seal stays idempotent across resume), refuses
> typed before any store write when a citable step was skipped/failed or its log/artifact is gone,
> and the derived verdict follows the step outcomes. The run timeline shows which steps became
> evidence (evidence ids, tiers, log/result/artifact digests) and the receipt detail cites the
> workflow source. No route/contract/golden/binding change (step result and evidence detail are
> existing opaque JSON). Evidence: [`docs/gaps-workflow-evidence.md`](gaps-workflow-evidence.md) —
> `cargo test -p codedond --test workflow_routes` (3 new real-binary tests: auto-collect → seal →
> verify; skipped step refusal; missing-artifact refusal; restart/resume keeps the one receipt and
> its citations), engine unit tests for the source/tier/builder, and Vitest for both UI surfaces.
> Honest remainder is in that document's §8 (the source asserts its producer like every import; no
> per-step skip opt-out; subject captured after the steps ran).
>
> **Update 2026-12-03 (phase B4c landed — attach browser, source rendering, filter conditions):**
> the three honest remainders of row 9 are **closed**. One additive route (`GET /v1/dap/processes`,
> a bounded read-only pid/name/arch listing through the engine, unprivileged and typed-refused on
> failure) powers a real Launch/Attach **tablist** in the Debug dock: a keyboard process picker,
> selection via a native radio group, and an attach that writes the pid under the adapter's own
> spelling (`processId` for debugpy/dlv/netcoredbg, `pid` for lldb-dap/codelldb; the engine accepts
> both and refuses a contradictory pair). `DapFrameView.source_reference` plus a read-only **Source**
> pane renders the selected frame's source: a workspace file through the existing `files_read` route
> with the stopped line highlighted and a clickable path, an outside path shown-but-never-opened, or
> the adapter's `sourceReference` through the existing `POST …/source`. Frame and source keyboard
> navigation are covered. Exception-filter **conditions** are edited per filter, sent on
> `setExceptionBreakpoints` only when advertised, and remembered with the enabled ids per workspace
> in `debug.json` (also persisted with no session through `dap_config_set`). Evidence:
> [`docs/gaps-debug-attach.md`](gaps-debug-attach.md) — engine `tests/dap.rs` **6 passed + 1 ignored**
> (attach browser + pid attach, plus engine unit tests), DAP crate 63, Playwright
> `e2e/debug.spec.ts` **8 tests × 2 browsers** including the three B4c tests with axe 0, refreshed
> `docs/evidence/parity/ide-debug` capture, contract revision 21 (239 route templates, 505 golden
> cases). No named row-9 remainder is left; the limits that remain are recorded in
> `gaps-debug-attach.md` §6 (Windows protected-process architecture, real lldb-dap attach shape is
> config-tested only, bounded 256 KiB source read).
> **Update 2026-12-03 (phase B1b — library/tools rows closed):** the four named library/tools gaps
> are implemented. (1) **Library extras views**: the seven generated indexes
> (wiki/workflows/corpora/tools/dependencies/app-docs/languages) are read-only routes
> (`GET /v1/library/extras`, `/{id}` with filtered paging) and a new Library **Extras** surface —
> an index the root does not carry is listed **unavailable with its missing file**, never as empty
> rows, and the two upstream repositories without a licence file carry that caveat verbatim.
> (2) **Repo scraper**: the old Python `reposcrap` worker is replaced by a native engine index
> (`GET|POST /v1/repos/index`, `GET|DELETE /v1/repos/index/{id}`) — a bounded scan of an owned clone
> or one registered trusted directory, per-file size/SHA-256/language/detected licence, substring
> search, `confirm:"call"` writes, new `repo_index_not_found` (404) — plus a **Repositories** Library
> surface. (3) **MCP**: the `fmt_*` family is declared for real (`fmt_capabilities`/`fmt_detect`/
> `fmt_inspect`/`fmt_extract_text`/`fmt_convert`, driven through the existing `fmtmcp` sidecar) plus
> `library_extras` and `repo_index`/`repo_index_search`: **45 tools / 7 resources / 7 templates**,
> `codedon-mcp/4`, and the `fmt_*` refusal row is gone (only the protocol-level refusals remain).
> (4) **Record usage snippets**: real call sites (`catalog/usage.json`) and recorded examples
> (`catalog/examples.json`) on the record, with a fourth inspector tab and copy actions — no
> synthesised snippets. Contract revision **20** (238 route templates, 502 golden cases). Evidence:
> [`docs/gaps-library.md`](gaps-library.md) — engine real-binary tests (repo index, fmt sidecar,
> MCP stdio round trip), library extras/snippets tests, Playwright `e2e/gaps.library.spec.ts` 6/6 in
> Chromium **and** WebKit (axe 0, keyboard, recorded commands), new `docs/evidence/b8.12/` captures,
> refreshed parity `ide-library`/`ide-record` (35/35 harness), Vitest + typecheck/lint/bindings.
> Honest remainder in the evidence: extras are presentation and outside `catalog_digest`; the repo
> catalogue has no content full-text and no watcher; the old four-phase scrape policy is not
> reproduced; `fmt_convert` keeps the old docx/md/html filename rule.

> **Update 2026-12-03 (gap phase reposcrap — the repo-scraper phase owner is closed):** the old
> Python `reposcrap` four-phase pipeline (`add` → `scan` → `extract` → `refresh`, plus
> search/context/list/report) is now **native Rust**, not just the B1b bounded index. `add` clones a
> git URL shallowly (depth/branch/name, refused unless `force`) into `<data>/reposcrap/<name>/repo`
> and records url/commit/branch/commit-date/clone-date; `scan` detects Rust workspace/package
> candidates (members/globs/exclude, path-dependency closure, deps/lines/tests/entry), JS/TS package
> candidates, Python modules, docs (README/docs/RFCS/ADR, capped + deduped) and CI, and writes
> `scan.json` with no copying; `extract` applies the licence policy (`permissive` / `index-only` /
> `all`, allowlist MIT/MIT-0/Apache-2.0/BSD/ISC/MPL-2.0/Unlicense/0BSD/Zlib, dual all-allowed),
> payload budgets, the shared walker exclusions (`.git`/target/node_modules/vendor/caches, symlinks,
> binaries, >1 MiB), per-candidate `SCRAP.md` + hashes, `catalog.json` / `inventory.min.json` /
> `llms.txt` / `ATTRIBUTION.md` / `REPORT.md`, and an optional `cargo check` recorded honestly as
> pass/fail/unverified; `refresh` fetches and **fast-forwards**, refuses a diverged clone with a typed
> `reposcrap_diverged` before any merge, plans through `git archive` in a dry run (nothing written),
> diffs candidates by payload hash and rewrites only the added/changed ones, writes `CHANGES.md` and
> re-pins every record. `search` is a SQLite FTS5 index over catalogued files with a literal/regex
> linear fallback, `context` is a deterministic byte-bounded pack, and `report` reuses the existing
> `pdf-writer` renderer (Markdown + deterministic PDF). Routes: **11** `/v1/repos/scrap*` templates;
> UI: a **Scrapbooks** Library surface (list/add/scan/extract/refresh/search/context/report, jobs
> polled through `job_get`); Tauri commands for all ten actions. Evidence:
> [`docs/gaps-reposcrap.md`](gaps-reposcrap.md) — unit tests (detection policy/refusals/hashes/context),
> the real-binary gate `crates/engine/tests/reposcrap.rs` (add → scan → extract → search → context →
> report → dry-run → applied refresh → diverged refusal), Playwright
> `e2e/gaps.reposcrap.spec.ts` (Chromium + WebKit, axe 0, keyboard, recorded commands) and the
> `docs/evidence/reposcrap/` captures. **Contract revision 28 is blessed**: `VERSION`, `schema.json`,
> `SCHEMA_REVISION` and `ContractInfo` carry revision 28 with digest
> `fnv1a128:61e9aeecba0df34463460b760dab7e21`; 24 type fixtures bring the golden set to 617 cases,
> the route table to 275 templates, `ErrorCodeVocabulary` adds the four `reposcrap_*` codes, and
> `crates/engine/tests/core.rs` asserts 275 mounted routes (gap doc §5).
> Honest remainder: no watcher on a scrapbook; refresh is fast-forward only; the licence classifier is
> a content heuristic (not legal advice); `--check` executes build scripts; `reposcrap.db` is a cache
> that refresh reindexes per book (not per candidate).

> **Update 2026-12-03 (gap phase reposcrap-watch — the index/watcher rows are closed):** the
> scrapbook **content full-text** and **watcher** rows are now real. (1) The shared
> `<data>/reposcrap.db` is replaced by **one persisted SQLite FTS5 index per book**
> (`<data>/reposcrap/<name>/index.db`) with an incremental transaction on extract/refresh (a
> candidate is re-read only when its `(hash, payload path, kind)` changed), a read-only search path
> that never rebuilds (a missing/stale/corrupt book falls back to the linear scan for that call and
> says `fts5: false`), a durable **reindex** job, `PRAGMA quick_check` corruption quarantine +
> rebuild, and hard bounds (2,000,000 rows / 20,000 files / 400 chars per line) recorded as
> `truncated`. (2) A `notify` **clone watcher** observes each clone's `.git` (HEAD, packed-refs) and
> `.git/refs` with a 750 ms debounce and one timer (no busy loop, no duplicate jobs), records
> `update_available` + `last_check` in `meta.json`, and can run a refresh as the existing
> `reposcrap_refresh` B3 job when the per-book **auto-refresh** setting is on (default **off**, one
> deliberate opt-in); **Check now** fetches when the clone has a remote and records the comparison
> without refreshing. (3) The Scrapbooks panel paints index state/counts, the update flag/badge,
> the watcher status and the persisted auto-refresh checkbox, offers **Refresh index** and
> **Check now**, and search has its own pending state so it stays responsive. Evidence:
> [`docs/gaps-reposcrap-watch.md`](gaps-reposcrap-watch.md) — engine unit tests
> (incremental/corruption/bounds, debouncer via a fake event source, refs advance detection), the
> real-binary gate `crates/engine/tests/reposcrap.rs` (restart-persistence/corruption/reindex,
> watcher update-mark and auto-refresh off→on with exactly one job), Playwright (Chromium + WebKit,
> axe 0, keyboard) and Vitest labels. Wire (additive, **blessed at revision 30**: `VERSION`
> `schema_revision=30` digest `fnv1a128:aced9c55dc01785f123003e1c9d97d69`, 641 golden cases, 286
> route templates, `SCHEMA_REVISION=30` + `CHANGELOG` section; the full workspace suite is green at
> 1616 passed / 0 failed): 3 routes (283 → 286 templates), 5 new types +
> `ReposcrapBookView.index/update_available/auto_refresh/last_check` and
> `ReposcrapListResponse.watcher`. `reposcrap.db` no longer exists; the old shared-cache statement is
> superseded.


> **Update 2026-12-03 (terminal-app follow-up — the B8.2/B8.8 §7 terminal rows are closed):** the
> launcher now runs the engine-computed **exact** argv and appends the one documented Claude Code
> injection (`--mcp-config <abs>`) **only when the project `.mcp.json` is actually wired** (written by
> the config route, parsed and carrying the `codedon` entry); no other CLI gains a flag. The presets
> route has a **bounded 60 s detection cache** with an explicit `refresh` bypass and honest
> `cached`/`age_ms`/`stale`/`error` metadata (the UI prints the cache line, a stale-after-failed-refresh
> state, and a Refresh button in both the launcher and the Agents panel). The adapter install is a
> **durable B3 job** (`adapter_install`, `202 Accepted`): progress is `/v1/jobs/{id}/log`, cancel and
> retry are the job routes, and the Agents panel shows the phase/log with Cancel/Retry; the fake-npm
> matrix, a cancelled-job case and an opt-in real-npm operator test (allowed to fail honestly) cover it.
> The terminal **side list navigates with `Alt+Shift+↑/↓`** (selection + DOM focus, wrapping, distinct
> from `Alt+1…9`, accessible names with kind + status word). Agent attention/exited while unfocused
> raises one **deduped** toast + `notification_show`, now asserted end-to-end through the bridge
> (one per tab/status, no poll storm). When the daemon is unavailable the dock shows the exact reason
> and a one-click **Start terminal daemon** (same bounded resolver/staged spawn; no fake in-process
> PTY). Evidence: [`docs/gaps-terminal.md`](gaps-terminal.md) — engine `agents_workflow` tests
> (cache/refresh/wired-injection/durable-install/cancel), the fake-npm matrix + the `[IGNORED]` real
> npm gate, Vitest model cases, and Playwright in Chromium + WebKit (exact argv, injected argv,
> side-list chords, dedupe, daemon start) with axe 0; refreshed `ide-terminal-launcher` captures.
> **Still `[NOT RUN]`:** a real Windows toast photographed in the actual Tauri window (the bridge
> records `notification_show` but a real OS toast needs the gate-4 real-webview run), and a real npm
> network install (opt-in operator gate, not CI).

> **Update 2026-12-03 (terminal build gaps — in-process PTY fallback + argv-verbatim launcher +
> real-toast operator gate):** the "no in-process PTY by decision" row is now **closed the other
> way**: when no `codedon-terminald` can be resolved (or a daemon dies before a new session), the
> shell opens a **real PTY in its own process** using the vendored `terminald` session
> (`portable-pty` + `alacritty_terminal`), streams it through the same watermark/coalescer/raw
> Channel path, accepts input/resize/kill and reports `backend: in-process` with the exact reason,
> the "not durable" limit and a **Start terminal daemon** action that preserves the live fallback
> panes. Only **new** sessions fall back; live daemon sessions are untouched, and nothing claims
> daemon durability (no pid/protocol/executable facts, no cross-restart reattach, no `attention`
> heuristic). The launcher now sends the engine's **exact argv** over terminald minor-4
> `exec-argv-v1` (`terminal_attach` gained `argv` and `env`), so no shell-quoted command line is
> built or re-parsed; the persisted layout carries the argv array for recent/relaunch rows, and an
> older daemon gets the typed `unsupported_in_protocol_minor` refusal. The real-toast item is now an
> **operator gate**, not a claim: `show_notification` is factored out of the command and
> `tests/notifications.rs` drives the production `tauri-plugin-notification` wiring with a real
> `AppHandle`; `tools/verify-windows-toast.ps1` is the exact runner and prints the host's
> `ToastEnabled` (this host is 0, so the rendered-toast visual check stays `[OPERATOR]`).
> Evidence: [`docs/gaps-terminal-fallback.md`](gaps-terminal-fallback.md) — shell `terminal::` unit
> tests (argv verbatim, typed input, resize, exit 7, kill, snapshot reattach seed, status lines,
> producer-named transcript), `e2e/terminal.spec.ts` in Chromium + WebKit (fallback banner, stream
> through the raw Channel, one-click start, exact-array `terminal_attach` body), Vitest
> layout/recent-argv cases, the shell `cargo test` suite (132 lib + 4 bindings + 3 event_view), the
> `codedon-terminal` 55-test suite, `cargo deny check`, `python tools/check_dag.py` and the UI gates
> (the workspace-wide `cargo test` was blocked by the concurrent phase's in-flight dependency churn —
> a rustc ICE / missing-rlib state, not this phase's crates). **Still `[NOT RUN]`/`[OPERATOR]`:** a
> photographed real Windows toast (host `ToastEnabled = 0`; exact runner recorded), real-webview
> WDIO, real screen-reader pass and real npm network install.

> **Update 2026-12-03 (terminal durability/attention — the fallback's honest limits are narrowed and
> the multi-client claim is now tested):** every **in-process PTY fallback** session persists a
> bounded transcript journal + atomic lifecycle record under
> `<app-data>/terminal/fallback/<session>/` (last 1 MiB, head drop flagged `truncated`; `sync_data`
> at most once per 250 ms plus once at finalize; ≤ 64 retained sessions; the record names the writing
> app instance). After a restart the dock offers each journal as **read-only scrollback** with a
> "process is gone" banner and **Reopen** starting a fresh session with the recorded argv/cwd/env —
> there is no fake reattach (a live session is explicitly refused by the restore command). The
> fallback's **attention** is now a documented heuristic (`codedon-fallback-attention/1`: blocked
> prompts, OSC 9/777/99, BEL, short `?` questions, non-zero exit), quiet-gated and bounded; every
> fact is `certainty: "heuristic"`, painted `needs you (heuristic)` in the tab/side list/inbox, and
> deduped through the existing single `unfocusedNotice` path (one toast per tab/status, asserted in
> both browsers) — it never overrides a certain `exited`/`done`. `terminal_wait --for attention` now
> works on the fallback and names the heuristic. When the daemon becomes available, one-click
> **Relaunch in daemon** creates a new argv session with the same cwd/env and ends the fallback only
> after the daemon confirms the new session (a refusal keeps the fallback and says so). Multi-client:
> one fallback PTY fans out every chunk once to every attached pane; it closes only when the **last**
> subscriber detaches or on an explicit kill (journal finalizes `closed`/`killed`). Three shell
> commands were added (`terminal_fallback_state|restore|promote`) with the regenerated
> `commands.json`/`capabilities/main.json`; **no `/v1` engine contract revision changed** (still 31).
> Evidence: [`docs/gaps-terminal-durable.md`](gaps-terminal-durable.md) — shell `terminal::` unit +
> manager tests (journal restart/read-only restore, heuristic attention, promote refusal, two-pane
> fan-out/last-detach close, journal-error honesty), `e2e/gaps.terminal-durable.spec.ts` in Chromium
> + WebKit (journal offer/scrollback/Reopen launch preservation, labelled/deduped heuristic attention,
> Relaunch success + honest refusal, axe 0), Vitest fallback model cases, and the UI gates. Honest
> remainder: the journal is a transcript, not a VT frame replay (read-only text); the heuristic can be
> wrong by design; hiding the dock detaches the last fallback subscriber and closes it (unlike a
> daemon session). The Promote success path is also covered by an **opt-in real-daemon** shell test
> (ran against the vendored `codedon-terminald` debug build on this host; it spawns and cleans up its
> own daemon). The workspace-wide `cargo test` did not complete inside this host's memory budget
> during the concurrent phase (`paging file is too small`); the shell/terminal crates' suites and
> every clippy/fmt/deny/DAG/THIRD_PARTY/UI gate passed — recorded in
> [`docs/gaps-terminal-durable.md`](gaps-terminal-durable.md) §9.
>
> **Update 2026-12-03 (MCP terminal control — the terminal-control MCP row is closed):** the MCP
> server now declares the **eleven** `terminal_*` tools over the engine's existing schema-revision-14
> routes: the four agent verbs (`terminal_list/read/send/wait`) plus `terminal_create`/
> `split`/`rename`/`focus`/`resize`/`close`/`transcript`. The suite is **62 tools / 7 resources / 7
> templates**, digest-pinned, `codedon-mcp/6` (a tool-surface change bumps the instructions version).
> Create/split take **`argv` only** — no tool schema carries the engine's `command` string, so no MCP
> call can run a line through a platform shell — and `terminal_create`/`terminal_transcript` gate on a
> registered **trusted** workspace (`workspace_not_trusted` before any daemon or write is contacted),
> with `cwd`/`path` parsed as root-relative paths (absolute paths/`..` refused). `terminal_focus`
> reports `intent_recorded` + `applied:false` (the shell applies it); `terminal_close` returns the
> engine's fenced-`409` `outcome:"refused"` as a structured result; `terminal_resize` marks itself
> advisory; `terminal_transcript` writes the daemon's bounded raw recording into a trusted workspace
> via the file-write route and returns **metadata + workspace-relative path + SHA-256** (refusing
> `transcript_too_large` with the metadata rather than silently truncating when the lossy decode
> exceeds the 1 MiB write cap). No route, type or contract revision changed (still revision 20).
> Evidence: [`docs/gaps-mcp-terminal.md`](gaps-mcp-terminal.md) and the tool table in
> [`docs/mcp-server.md`](mcp-server.md) — `crates/mcp/src/server.rs` lib tests, the fake-engine wire
> test (`crates/mcp/tests/fake_engine.rs`), the new
> `crates/engine/tests/mcp_terminal.rs` (real stdio → real `codedond` typed-unavailable/trust/argv
> gates always on; `#[ignore]` real `codedon-terminald` journey passed with
> `CODEDON_TERMINALD_BIN`), the updated `crates/engine/tests/mcp_tools.rs` (62-tool round trip) and
> the `/v1/mcp` status test; the e2e MCP probe fixtures read 62 tools / `codedon-mcp/6`.

> **Update 2026-12-03 (gap phase — full keybinding coverage landed):** the settings/keymap row's
> binding-count gap is closed. The compiled table now binds **48/48 `CommandId`s with 56 default
> bindings** (23 before) across four scopes — global 50, editor 4, search 1, terminal 1 — with a new
> `search` context, 0 conflicts, 0 resolver problems, 0 unbound commands, and a **16-entry
> platform-aware reserved-chord table** (the 7 webview chords plus 9 macOS-only OS chords, refused on
> macOS and legal elsewhere). The native menu table grew from 17 to **42 command items** (one entry
> per command, so no two menu accelerators can collide), and Settings → Keys is now a real editor:
> every command grouped by category, live chord + `when` context, per-binding recorder (Enter
> commit / Escape cancel / Backspace reset), rebind, per-row reset, search over command/chord/context,
> **conflict inspector** (resolver conflicts, problems, reserved list, "which command runs here?"),
> **Export** (an importable `codedon-keymap/1` document) and **Import file** (validated per-binding
> writes with an applied/refused report). Runtime: the renderer matcher is rebuilt when the resolved
> snapshot changes, so a newly recorded chord executes on the next keypress; `inspect()` and the
> resolver normalize `Mod`/platform spellings so a recorded `Ctrl+Shift+E` finds and conflicts with
> the `Mod+Shift+E` default it resolves to. Generated artifacts re-blessed (commands with
> **category**, default keymap with category/context, keymap vectors with 23 inspector vectors over
> `global`/`editor`/`search`/`terminal`, 2 conflict vectors and the reserved platform split; settings
> schema unchanged). Evidence: [`docs/gaps-keymap.md`](gaps-keymap.md) — Rust `codedon-config`
> **69 lib + 7 artifact tests**, Vitest **61 focused tests** (10 editor-model + 7 runtime + 38 B6
> conformance incl. the drift gates), Playwright `e2e/gaps.keymap.spec.ts` **6 journeys × 2 browsers**
> (rebind→execute, conflict→reset, inspector, export/import→execute, axe 0), and the parity
> `ide-settings`/`ide-menu` captures regenerated. Honest remainder: real-window native accelerators
> and real WebView2/WKWebView key delivery remain gate-4 `[NOT RUN]`; a recorded chord is stored
> platform-specific (resolution normalizes it); export is clipboard-only (no file-dialog capability);
> the macOS reserved list is curated, not exhaustive; 42/48 commands are menu items (6 are
> palette/Keys-only by design); no per-workspace keymap and no one-click conflict auto-resolution.

> **Update 2026-12-03 (gap phase — editor minimap landed):** matrix row 25's documented minimap drop
> is retired, and the editor row's minimap note now reads "implemented". A **first-party CM6 canvas
> minimap** (`apps/codedon/src/lib/editor/minimap.ts`, no dependency) draws one DPR-aware canvas on
> the pane's right edge: one coalesced rAF per visible redraw over a cached base (document changes
> rebuild it after a 120 ms burst debounce so the 50k-line keystroke→paint budget is untouched),
> per-line indentation/token-ish blocks on small documents and per-row density buckets above that,
> a viewport overlay, click/drag selection + scroll, theme-token repaint on `codedon:theme`, and
> `aria-hidden` with no focus surface. It disables itself with a typed reason above 2 MiB / 150k
> lines. `editor.minimap` is a shipped Settings → Editor switch (default **on**, per research §2;
> the old product had none, so this is not a parity regression being reclaimed), persisted through
> the normal settings write path and applied live to open T1 editors through a compartment; the
> `editor.minimap.toggle` command (View category, `Mod+Alt+N`) and the View → "Toggle Minimap" native
> menu item are the non-Settings paths. Evidence: [`docs/gaps-minimap.md`](gaps-minimap.md) — 14
> node projection tests, 13 browser-mode CM6 tests × Chromium + WebKit (draw/coalescing/viewport/
> theme/click/drag/T2/disable/**50k-line smoke**: first draw 5–11 ms, debounced rebuild ≤ 0.2
> ms), Playwright `e2e/gaps.minimap.spec.ts` 4 journeys × 2 browsers + Chromium capture with axe 0,
> new capture `docs/evidence/gaps-minimap/ide-minimap.png`, refreshed
> `docs/evidence/{parity,b8.3-b8.6}/ide-highlights.png`; Rust `codedon-config` 70 lib + 7 artifact
> tests and the re-blessed `settings.schema.json`/`commands.json`/`default-keymap.json`. Honest
> remainder: v1 is monochrome (token colours are a separate measured step), T2/T3 documents never
> paint it, and the real-webview (WebView2/WKWebView) run stays gate-4 `[NOT RUN]` like the rest.

> **Update 2026-12-03 (gaps-adapter-install — adapters are installable, digest-pinned, never
> bundled):** the last open item of `docs/research/remaining-alternatives.md` §6 and
> `docs/gaps-dap.md` §4 item 5 ("no adapter is bundled") is implemented for the four adapters with
> standalone permissive artifacts. A committed manifest (`apps/codedon/src-tauri/dap-adapters.json`)
> pins **CodeLLDB 1.12.3** (MIT; VSIX, 50,943,475 B, `a916e509…e8f51a`), **dlv 1.27.2** (MIT; zip/tar,
> 12,410,128 B Windows, `630b5b9b…`), **netcoredbg 3.2.0-1092** (MIT; 3,524,161 B Windows,
> `3c410a45…`) and **debugpy 1.8.22** (MIT; one exact universal wheel via
> `python -m pip install --target`, 5,374,857 B, `a9e9d355…`) per platform, with byte lengths and
> SHA-256 for each artifact. The shell downloads with its existing `reqwest`, verifies the digest
> **before** extracting, refuses traversal/symlink/expansion archives, installs atomically under
> `<data>/dap/adapters/<id>/<version>` and rolls back on failure; the engine detects a managed
> install exactly like a user-configured one and reports path/version/**digest**
> (`DapAdapterInfo.digest`, contract revision **24**, 546 golden cases, no route change — install/
> uninstall/status are shell-local commands). Settings → **Adapters** shows the consent line
> (artifact, size, SHA-256, URL, licence), Install/Update/Reinstall/Uninstall, a job with progress and
> a bounded log, and actionable typed errors; the Debug dock's missing-adapter state points there.
> **`lldb-dap` stays detect-only** with the typed reason `no_standalone_artifact` and its exact manual
> instruction (`xcode-select --install` / `winget install LLVM.LLVM` / distro package) — no download,
> no administrator, no elevation. Evidence: [`docs/gaps-adapter-install.md`](gaps-adapter-install.md)
> — DAP crate **47 passed** (managed-install record/detection), engine `tests/dap.rs` **8 passed + 1
> ignored** including the new managed-install wire/resolve test, shell installer unit tests
> (digest mismatch, traversal, rollback, pip seam), hermetic real-HTTP fixture **3 passed**, the
> `#[ignore]` real-network digest check **PASS** for every host artifact, Vitest **485 passed**,
> Playwright `e2e/gaps.dap-adapters.spec.ts` **3/3 in Chromium and WebKit** with axe 0. Honest
> limits (in the evidence): debugpy is tied to the interpreter that installed it, dlv's cosign
> signature file is not re-verified (the same SHA-256 is pinned), a running atomic install cannot be
> cancelled mid-swap, and installing codelldb does not grant the macOS debugging entitlement.
>
> **Update 2026-12-03 (real-adapter round — the debugger against installed real adapters):** the four
> pinned adapters are now installed **through the digest installer** and driven end-to-end by the
> real `codedond` engine: CodeLLDB 1.12.3 debugs a Rust binary (line breakpoint → locals/setVariable/
> evaluate → conditional breakpoint → step → run-to-cursor → restart → disconnect), debugpy 1.8.22
> runs a Python script from its managed `pip --target` site (locals/setVariable/evaluate/exception
> filters/exit 0), netcoredbg 3.2.0-1092 debugs a .NET 8 assembly (breakpoint/locals/evaluate/exit 0),
> and CodeLLDB attaches to a running process by `pid`, pauses and reads threads. dlv 1.27.2 is
> installed/detected/handshake-tested (no Go toolchain on the host for a Go debuggee); lldb-dap stays
> detect-only. Ten real-adapter incompatibilities were found and fixed (detection probes for
> CodeLLDB/dlv, managed-debugpy argv duplication + pip requirements + staging `PYTHONPATH`, missing
> CodeLLDB `lang_support` extraction, `Variable.presentationHint` object shape, plain exception
> filters without the filter-options capability, restart arguments, relative `program`, forward-slash
> workspace paths). Evidence: [`docs/gaps-real-dap.md`](gaps-real-dap.md) — opt-in installer gate
> **1 PASS**, DAP protocol gate **1 PASS**, engine gate **5 PASS**, all four digests verified before
> extraction; no route/type/golden change.

> **Update 2026-12-03 (gap phase — the scrapbook `report.pdf` and the Project Test action):** the
> B8.7 package's one dated refusal is **retired** and matrix row 2's named "no project *test*
> button" remainder is **closed**. (1) `GET /v1/scrapbooks/{id}/report.pdf` now serves a real PDF:
> one typed `ScrapbookReport` document (title, generated date, catalogue summary, note, every entry
> with path/bytes/SHA-256/language/licence, the pre-cap count) feeds both the Markdown and the new
> PDF renderer, so the two artifacts cannot drift. The PDF is drawn in-process by `pdf-writer`
> 0.15.0 (MIT OR Apache-2.0, already in the lock/`THIRD_PARTY.md` through `typst-pdf` — the direct
> edge adds no crate): base-14 Helvetica/Helvetica-Bold/Courier with `/WinAnsiEncoding` (no font
> embedded), a pinned `/CreationDate` + `/ModDate` from the catalogue record (no clock, no `/ID`),
> 2,000-entry/240-page bounds that state any truncation, Markdown-cell + PDF-string escaping,
> cp1252 encoding with `?` for outside-Latin-1 text (recorded), `Content-Type: application/pdf`,
> `Content-Disposition: attachment; filename="<id>-report.pdf"` and **`ETag` = the bytes' SHA-256**
> (the Markdown route publishes its own). The Projects → Scrapbooks detail has **Download PDF** and
> **Download Markdown**; the shell command returns the engine's exact bytes + digest and the webview
> saves them as a Blob (no path resolved, no file written by the shell). (2) The project detail gains
> **Test** and an engine-derived test status. Test is the **existing** checks/jobs family:
> `POST /v1/checks` gained one additive optional `CheckRequest.path` (workspace-relative cwd, `None`
> default), the engine confines it below the trusted workspace root
> (`codedon_core::confine`) and runs the same `cargo test --message-format=json` job/parser/cache;
> a directory with no Cargo project answers **422 `check_not_cargo`** ("no test command was
> detected"), and absolute/`..`/symlink-escaping paths are 400 `invalid_path` before any spawn. The
> status row reads the existing `GET /v1/checks` records (`kind: "test"`, root-relative `cwd` =
> project directory) — `not run` when there is none, never a local pass — and the detail links
> Jobs and the Problems dock. Two real defects found by running a real `cargo test` job are fixed:
> the scaffolder's generated `app/src/main.rs` interpolated the TOML `members` fragment inside its
> greeting string literal (invalid Rust; `check` was `skipped`, so nothing had caught it) — a new
> `member_list` token + a regression test; and `codedon-jobs`' `env_clear()` allowlist lacked the
> Windows system-directory variables rustc's MSVC linker discovery reads, so `cargo check` (no link)
> passed but a real `cargo test` failed with `link.exe not found` — the install-location variables
> are now allowlisted with the reason. Evidence: [`docs/gaps-scrapbook-project.md`](gaps-scrapbook-project.md)
> — engine `tests/projects.rs` **6 passed** (real binary/socket/jobs: the PDF route + determinism +
> extraction, and a real project `cargo test` job with its refusals), `scrapbook_report` unit tests
> **9 passed** (lopdf-parsed text, pagination/truncation, escaping, WinAnsi, pinned metadata), the
> scaffolder regression test, Vitest project-test model cases + the command-registry drift test,
> Playwright `e2e/b8.projects.spec.ts` **8 tests × Chromium and WebKit** (the two new journeys — the
> report download events and the project test body `checks_start {root, kind: "test", path:
> "b8-app", refresh: false}` — plus the six existing Projects/RecordView journeys; 18 passed / 2
> skipped [the Chromium-only captures], axe 0) and the new
> `e2e/gaps.scrapbook-project.captures.spec.ts` captures
> `docs/evidence/gaps-scrapbook-project/{ide-projects-test,ide-scrapbook-report}`, with
> `docs/evidence/parity/ide-projects` (+ the B8.7 copy) refreshed to show the Test row. Contract
> note: the only wire change is the additive optional `CheckRequest.path` (fixture leaves it `None`,
> so canonical goldens do not drift); `VERSION`/goldens/`SCHEMA_REVISION` were deliberately left to
> the batch's combined bless. Honest limits in the evidence: WinAnsi-only PDF text (no CJK), 2,000
> entries / 240 pages, Test is Cargo-only (other ecosystems are a typed refusal, not a guessed
> command), and the persisted check record carries no job id (the job id is announced by the start
> response and visible in Jobs).

> **Update 2026-12-03 (gap phase — LSP polish: deltas/range, hint acceptance, client lens commands,
> config watch, server signature triggers + per-language commands):** the five follow-ups named in
> [`gaps-lsp-remaining.md`](gaps-lsp-remaining.md) §6 (items 1–5) are **closed**, with **no new route
> or wire type** — the whole round lives in `codedon-lsp` (client capability + delta decoding + the
> fake server's matrix) and the engine's LSP service/UI mapping. (1) The client now advertises
> `semanticTokens.requests.full.delta` and `range`, and the engine keeps a per-document
> `resultId`+data cache: a delta-capable server answers `full/delta`, the engine splices the edit
> list (and falls back to `full` on any splice/`ContentModified` error), while a range-only server is
> asked for the whole document as one `range` request. The response stays the decoded token list, so
> the contract is unchanged. (2) An inlay hint that carries `textEdits` is accepted through the
> **existing** `POST /v1/lsp/edit/preview` route (`action:"inlay_hint"` at the hint position) and the
> existing `edit/apply` plan gate: the engine re-reads the hint, refuses a display-only hint with
> `inlay_hint_without_edit`, and nothing is written until the user presses Apply. (3) Known
> client-side lens commands (`editor.action.showReferences`, `*.showReferences`,
> `editor.action.goToLocations`/`peekLocations`, `editor.action.goToLocation`) are mapped to in-app
> navigation (one location opens directly; several open a keyboard-labelled location dialog) instead
> of the read-only refusal; unknown ids keep the typed `client_command` refusal as text, never a dead
> control. (4) A debounced watcher (200 ms poll, 250 ms quiet) reloads `<data>/lsp.json` and every
> known workspace's `.codedon/lsp.json` after an external edit, reconfigures the pool, restarts the
> running servers and stops newly disabled ones; an engine-written file is already in memory, so one
> settings write still restarts a server once, not twice. (5) The server's own
> `signatureHelpProvider.triggerCharacters` are read through the existing generic request route
> (`method:"signatureTriggers"`, a capability probe, no new route) and the editor triggers on them
> (falling back to `(`/`,`), and `workspace/executeCommand` selects the server by the language of the
> document its arguments name (`file://` URI → language server), keeping the documented
> first-enabled fallback when no document is locatable. Evidence:
> [`docs/gaps-lsp-polish.md`](gaps-lsp-polish.md) — `codedon-lsp` 42 unit + 20 fake-matrix, engine
> `tests/index_lsp.rs` 18 real-binary tests (delta/stale/range, hint plan/apply/refusal, both config
> watchers, trigger probe, two-server command routing), the debounce unit test, Vitest model 19,
> browser-mode 17 × Chromium+WebKit and `e2e/gaps.lsp-polish.spec.ts` 4 × 2 browsers with axe 0.
> Contract: **no route, type, VERSION or golden change**; revision left to the batch's combined bless.

> **Update 2026-12-03 (gap phase — real LSP servers: rust-analyzer + typescript-language-server):**
> the last LSP follow-up — "only the fake server has ever spoken the new surfaces" — is **closed**.
> rust-analyzer **1.99.0** and typescript-language-server **6.1.0** (with tsserver from TypeScript
> 6.0.3) are installed outside the tree and drive both an opt-in protocol job
> (`crates/lsp/tests/real_servers.rs`, 5 `#[ignore]`d tests) and an opt-in end-to-end engine job
> (`crates/engine/tests/real_lsp.rs`, 1 `#[ignore]`d test) over a real Rust crate and TypeScript
> project in one workspace. Surfaces exercised through the real engine: detection/version probe,
> initialize/capabilities, `workspace/symbol` (both languages), hover/completion/signature/definition/
> references/documentSymbol, formatting, code actions, rename preview + apply, inlay hints,
> semantic tokens full + **delta** + range, code lenses, pull diagnostics (`resultId` → second pull),
> signature triggers, `workspace/executeCommand` (tsserver), server restart, per-workspace config
> write + external config-watcher restart, and disabling a server. The run found and fixed **six real
> incompatibilities the fake server could not expose**: (1) detection probed the *server command*
> instead of `version_argv`, so every real install timed out after 3 s; (2) the client omitted the
> LSP-required `semanticTokens.tokenTypes`/`tokenModifiers`, and rust-analyzer refused `initialize`
> outright; (3) real servers answer lower-case-percent-encoded Windows URIs (`file:///c%3A/…`,
> `file:///c:/…`) and every workspace-symbol row was refused — URI/path normalisation fixed;
> (4) a missing inlay-hint range was sent as a collapsed `0:0` range and real servers returned
> nothing — it is now the whole document; (5) `ContentModified` (`-32801`), rust-analyzer's
> "project still loading" answer, is now retried (bounded) for read-only requests instead of being an
> error; (6) a restarted server was never re-told about open documents — the engine now drops the
> bookkeeping on restart/config-watch/disable and re-opens on the next request (and preview sends
> `didChange` instead of a duplicate `didOpen`). A seventh, additive typed-handling change maps a
> server that advertises a provider but answers `MethodNotFound` for one document to the existing
> `lsp_capability_missing` (422) refusal rather than `lsp_server_failed` (502). No contract change
> (no route/type/`VERSION`/golden/`ErrorCode`). Evidence, versions, exact runner and remaining named
> limits: [`docs/gaps-real-lsp.md`](gaps-real-lsp.md). The deterministic gates stay the fake matrix
> (`codedon-lsp` 20 fake-matrix + engine `tests/index_lsp.rs` 19, including the new
> `--method-not-found` fake flag), and new unit tests pin the fixed shapes (capability arrays, three
> real URI shapes, probe-vs-spawn argv, inlay whole-document range).

> **Update 2026-12-03 (gap phase — debugger source editing: log points, run-to-cursor, inline
> values):** the B4c/DAP row 9 remainder "no breakpoint editing from the source pane" is **closed**,
> together with the three missing old-dock debugging behaviours. (1) The Source pane is now an
> editing surface: ArrowUp/Down (Shift = 10) moves a selected line, **F9** or the line marker toggles a
> source breakpoint, and the line's **condition/hit count/log message** are edited inline with
> labelled fields (Enter/blur commits) through the **existing**
> `POST /v1/dap/sessions/{id}/breakpoints` route — the whole file set is re-sent because DAP replaces
> it, and no source file is written. The engine's existing route gained real validation (positive
> line/column, 4 KiB expression cap, no control characters, and typed refusals for a
> condition/hit-count/log message the adapter does not advertise). The verified/unverified word is
> rendered beside the line and on the marker's accessible name. (2) **Run to cursor** is a new
> engine operation (`POST /v1/dap/sessions/{id}/run_to_cursor`, Ctrl+F10 / pane button): it appends a
> **temporary** source breakpoint, checks the adapter's verification **before** continuing, refuses
> typed (restoring the previous set) when the adapter does not verify it, continues the stopped
> thread, and at the next real `dap.stopped` removes the point and publishes the actual outcome
> (target line, the stop that happened first, or "the program ended") as an `important` console line —
> no synthesised stop, the session stays paused on a refusal. (3) **Log points** are breakpoints with
> a `log_message`; the Debug console now renders the engine's `dap.output` frames (bounded 2,000
> lines), so a log-point hit is a console line without a stop; an adapter without `supportsLogPoints`
> is a typed `dap_request_failed` and the field is disabled with the reason. (4) **Inline values**
> (`POST /v1/dap/sessions/{id}/inline_values`) relay the adapter's DAP `inlineValues` at the stop,
> fence the read on the stop generation, resolve the adapter's lookup/evaluatable forms through its
> own `evaluate`, and render them beside the stopped line; `supportsInlineValues` absent is documented
> in the pane. Evidence: [`docs/gaps-dap-source.md`](gaps-dap-source.md) — DAP crate **76 passed**
> (47 unit + 25 fake matrix + 4 conformance; 5 new fake-matrix cases), engine `tests/dap.rs`
> **12 passed + 1 ignored** (run-to-cursor verified/unverified/removal, inline values for all three
> forms + fence, log points over the real fake adapter, limited-adapter refusals), the DAP view model
> at **34** cases, Playwright `e2e/debug.spec.ts` **12 tests × Chromium and WebKit** including the
> four new keyboard/a11y journeys (axe 0 each), refreshed `docs/evidence/parity/ide-debug` capture
> (selected line + breakpoint marker + Verified + inline values + run-to-cursor). Contract revision
> **26**: two additive routes (259 → 261), five new types, `DapCapabilitiesView.inline_values`;
> **583 golden cases**, digest `fnv1a128:202c0b719dd917118d100a9998fcbe0b`. Honest limits in the
> evidence: run-to-cursor needs a source breakpoint an adapter verifies (no DAP runToCursor request
> exists), inline values are the adapter's own choice (50-row cap), the shell console window is
> per-session and empty after a webview reload, and real-adapter coverage remains opt-in/machine
> dependent.

> **Update 2026-12-03 (gap phase — SCM per-line staging + Info/Outline inspector):** matrix row 8
> `ide-scm` and the Git capability row now carry the old capture's two missing pieces. `POST
> /v1/git/lines` stages/unstages/discards selected added/removed lines and ranges (the patch is
> rebuilt from the listing's content-derived hunk ids: unselected changes become the target side's
> content, headers recomputed, CRLF kept, a partial no-trailing-newline selection refused as
> `git_invalid_hunk`); `GET /v1/git/info` and `GET /v1/git/outline` feed the right-hand React Aria
> **Info/Outline** tabs (path/status/language/size/stats/encoding/staged-unstaged split; document
> symbols from the language server with the tree-sitter route as the named fallback, a click opens
> the file at the line). Contract revision **27**: three additive routes (261 → 264), ten new
> types; **593 golden cases**, digest `fnv1a128:569d1c20f3cd831c101ad8b681276724`. Evidence: core
> git **26** tests, engine `tests/git.rs` **14**, Vitest **514** (SCM view-model 24), Playwright
> `e2e/gaps.scm-lines.spec.ts` **4/4** Chromium+WebKit (axe 0, keyboard, recorded line-decision
> bodies) plus `e2e/scm.spec.ts` 8 passed, and refreshed `docs/evidence/b8.1/ide-scm-*` /
> `docs/evidence/parity/ide-scm.*`. Honest limits in `docs/gaps-scm-lines.md` §6 (one file + side
> per decision, no three-way conflict editor, partial discard of a wholly deleted file stays a hunk
> action; real WebView2/WKWebView and screen-reader gates remain `[NOT RUN]`).

> **Update 2026-12-03 (gap phase — git history, blame and the remote verbs):** matrix row 8
> `ide-scm` and the Git capability row now also carry the SCM surface's history/blame/remote
> pieces. `GET /v1/git/blame` parses `git blame --porcelain` into bounded structured rows (line,
> commit, author, RFC 3339 author time, summary, boundary; uncommitted lines as git reports them);
> `GET /v1/git/history` is a bounded `git log` page with engine-computed **lanes and parent edges**,
> and `GET /v1/git/commit` / `GET /v1/git/show` give one commit's identity/body/changed files and
> one file's read-only text at a commit; `GET /v1/git/remotes` plus `POST /v1/git/fetch|pull|push`
> run **argv-only** network verbs with `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, a 120 s
> clock, credential-redacted progress lines, **no force push** and typed refusals for no remote, no
> upstream, detached HEAD, auth failure, divergence, non-fast-forward and remote rejection. The SCM
> panel is one React Aria tabbed surface — **Changes / History / Blame / Remote** — with a real
> lane-graph SVG, a commit detail + read-only file preview, a blame strip for the open editor file
> with a commit dialog, and a remote panel that explains why a verb is disabled. Contract revision
> **29**: eight additive routes (275 → **283**), nineteen new types, nine error codes;
> **636 golden cases**, digest `fnv1a128:9e2d5e282c1ebacb0f69cf97ffe41ff9`. Evidence: core git
> **33** tests (incl. real bare-remote round trip, divergence, 401 auth, redaction), engine
> `tests/git.rs` **19** (real binary + bare remote + typed refusals + trust), Vitest **527**,
> Playwright `e2e/gaps.git-history.spec.ts` **4/4** Chromium+WebKit (axe 0, keyboard tabs, recorded
> `git_*` bodies), existing `scm.spec.ts` 8 and `gaps.scm-lines.spec.ts` 4 still green, refreshed
> `docs/evidence/{parity,b8.1}/ide-scm*` and new `docs/evidence/git-history/`. Honest limits in
> `docs/gaps-git-history.md` §6 (the verbs are synchronous bounded requests, not durable jobs;
> blame is the open file at HEAD; no branch delete/rename; pull never merges/rebase; auth is
> whatever git already has; real WebView2/WKWebView and screen-reader gates remain `[NOT RUN]`).
>
> **Update 2026-12-03 (gap phase — durable remote jobs and branch management):** matrix row 8
> `ide-scm` closes the two remainders the git-history phase named. The remote verbs are now
> **durable B3 jobs** (contract revision **31**): `POST /v1/git/fetch|pull|push` preflights the
> plan locally (remote/upstream/detached/known divergence), submits the exact argv
> (`fetch --progress --prune --no-tags`, `pull --progress --ff-only --no-rebase --no-autostash`,
> `push --progress --porcelain --no-verify`) with the prompt-free env and the 120 s clock, and
> answers **202 + `JobView`**; the job log is the progress stream, `/v1/jobs/{id}/cancel|retry` are
> the cancellation/retry paths, a crash mid-verb recovers as **interrupted**, and the settle hook
> scrubs credentials from the log, classifies the typed refusal (`git_auth_failed`,
> `git_diverged`, `git_non_fast_forward`, `git_remote_rejected`, `git_timeout`, …), audits
> `git.remote` and publishes `git.changed`. `GET /v1/git/remote-jobs/{id}` returns the settled
> outcome or the typed refusal (`GitRemoteJobResultResponse`; no outcome/refusal for
> cancelled/interrupted). Branch management is exposed argv-only and never forced:
> `POST /v1/git/branches` (create), `/rename`, `/delete` (current branch protected, unmerged
> refused, remote-tracking delete is local-only) and `/upstream` (set/unset, ref must exist), with
> typed `git_branch_not_found|exists|checked_out|not_merged`; `GET /v1/git/branches` gains
> `upstream` per local row and the remote-tracking `remotes` rows with ahead/behind. The SCM
> **Remote** surface now shows the durable job card (phase, log, Cancel/Retry with reasons, typed
> refusal plan, interruption honesty) and a keyboard-operated branch menu with focus-trapped
> create/rename/delete/upstream dialogs. Contract revision **31**: five additive routes (286 →
> **291**), twelve new types, four error codes, **653 golden cases**, digest
> `fnv1a128:b88b35dad61fc482bfa7b807cdb7917c`; the announced breaking change is the verb routes'
> response type/status (`GitRemoteResponse` 200 → `GitRemoteJobResponse` 202). Evidence: core git
> **37**, engine `tests/git.rs` **22** (job 202→poll→result, auth failure + retry, cancel,
> hard-kill interrupted recovery, full branch lifecycle/refusals), Vitest **534**, Playwright
> `gaps.git-remote-jobs.spec.ts` 3 + the reworked `gaps.git-history.spec.ts` 4 = **14/14**
> Chromium+WebKit (axe 0, keyboard menu/dialogs), new
> `docs/evidence/git-remote-jobs/` and refreshed `ide-scm-remote`/parity `ide-scm`. Honest limits
> in `docs/gaps-git-remote-jobs.md` §6 (pull is one `git pull --ff-only`; outcome drift is observed
> after the operation; log redaction lands at settle; cancel cannot undo a push that already
> reached the server; retry re-runs the stored argv without the preflight; remote-tracking delete
> is local; the branch menu lives in the SCM surface, not the status bar; real webview/reader gates
> remain `[NOT RUN]`).

The verdict table and matrix below are the **original 2026-12-02 audit**, kept as the audit trail.
> For the current state read the B8.7/B8.8/B8.10 update blocks above and `docs/PARITY.md` §"The
> parity gate (as of 2026-12-03)".

## 1. Verdict in one page

> *This table is the original audit's verdict (2026-12-02). Current status: gate 1 PASS (35/35
> committed captures + assertions, `docs/parity/REPORT.md`); gate 2 PASS with the named no-cut
> ledgers; gate 3 PASS with the B1b gaps; gate 4 PARTIAL (macOS hardware, real-webview and
> screen-reader `[NOT RUN]`, no signed release); gate 5 this document.*

| gate from `PARITY.md` §"The no-cut gate" | result | evidence |
| --- | --- | --- |
| 1. All 35 old surfaces have a new capture and assertion | **FAIL** — 13 implemented, 9 partial, 13 missing; 0 committed screenshot/model artifacts; 1 real-app PNG total (`docs/evidence/step6/app-window.png`) | §3, §6 |
| 2. Every capability row has a passing contract/integration test | **FAIL** — Git, LSP depth, terminal app surface, agent terminal layer, projects/clones/scrapbooks/repos, bulk rename, file operations, packaging have no passing test as a surfaced feature | §4, §5 |
| 3. Library fully reachable, old data without migration loss | **PASS with gaps** — B1 proves read parity (322 entries, 4,518 files, 1,575 ranked rows, 322 projections) but "Use in project" is still disabled and `fmt_*`/`repo_*` MCP tools are still refused | B1 evidence; `RecordView.tsx:213-219`; `crates/mcp/src/server.rs:98-107` |
| 4. Windows and macOS both pass the full matrix | **FAIL** — CI covers engine crates on both OSes, but the app has no macOS launch evidence, no real-webview run (Playwright is a proxy), and no release artifacts | B6 §7; `playwright.config.ts:1-12`; §4 |
| 5. A written diff of what is missing | **THIS DOCUMENT** | §3–§7 |

**No-cut verdict: NOT PASSABLE.** The old app must remain the product. The top unacceptable gaps for a
replacement are (ranked in §7.2): Git/SCM, the terminal surface, projects/clones/scrapbooks, file
operations + bulk rename, content search/replace, LSP depth + diagnostics, editor splits/tab menu,
agent terminal workflow + ACP review/history, and B7 packaging/updates.

A second finding is documentary: **`PARITY.md` and `README.md` are stale** — both still treat B4, B6 and
B7 as scheduled/in progress while commits `97400e1` (B4), `52d039d`+`a9ab05f` (B5) and `5342127` (B6)
are landed with evidence files. `PARITY.md:10-17`'s "Current state" paragraph stops at B1–B3;
`README.md:22` says "B4's engine half landed and B4–B7 remain in progress". A parity document that
understates the build is as dangerous as one that overstates it: it hides completed work from the gate
and it keeps the capture/matrix status wrong in both directions.

---

## 2. Method and evidence base

Read end-to-end or line-targeted (all paths relative to their repo root):

- **New:** `docs/PARITY.md` (all), `docs/DECISIONS.md` (all), `docs/scaffold-phase-b1…b6-evidence.md`
  (all), `contract/v1/VERSION`, `contract/v1/golden/Routes.json`, `contract/commands.json`,
  `contract/v1/golden/LspRequest.json`, `apps/codedon/src/components/{ActivityBar,AppShell,Sidebar,
  SearchSidebar,TerminalPanel,StatusBar}.tsx`, `lib/model/shellReducer.ts`,
  `components/library/RecordView.tsx`, `components/agent/AgentPanel.tsx`,
  `components/home/HomeView.tsx`, `components/dap/DebugView.tsx` (grep), `components/b3/*`,
  `components/b5/*`, all 9 `e2e/*.spec.ts` test titles, `playwright.config.ts`,
  `crates/mcp/src/server.rs` tool declarations, `crates/engine/src/http/*` module list,
  `crates/engine/tests/*` list.
- **Old:** all 35 `docs/img/ide-*.png` (inspected individually), `docs/gpui.md`
  (`:179-965` route parity, `:1833-3104` queue/terminal, `:3948-4067` Git/LSP/splits, headings for
  every surface), `docs/rust-engine.md:179-965` and `:1263`, `docs/terminald.md`,
  `docs/terminal-control.md`, `docs/agents.md`, `docs/claims.md:75-100`,
  `tools/assert-ui.ps1` (matrix names and assertions).
- **Commands run for the counts in this document** (not a replacement for reading the evidence):

```text
# new route count and families
$js = Get-Content contract/v1/golden/Routes.json -Raw | ConvertFrom-Json; $js.routes.Count
# -> 157; families: agents 23, library 20, receipts 18, dap 16, stages 9, lsp 8, workflows 7,
#    workspaces 6, documents 6, jobs 5, files 5, terminal 5, tools 4, search 3, checks 3, mcp 3,
#    recipes 3, security 2, tasks 2, convert 2, events 2, index 2, health 1, shutdown 1, recent 1

# new evidence commits (no B7 commit exists)
git log --oneline -20
git -C . log --oneline --all --grep "B7"      # only the parity-matrix docs commit, no phase work

# committed capture artifacts in the new repo
(Get-ChildItem docs -Recurse -Filter *.png -File | Measure-Object).Count   # -> 1

# old capture matrix
Select-String tools/assert-ui.ps1 -Pattern "'ide-[a-z-]+'\s*="              # -> 35 matrix entries
```

Audit limits: the new app was not launched (no Tauri window, no engine process); statuses are
"does a reachable surface + passing assertion exist in the committed evidence", not a manual UX test.
The old app was not launched either; old behaviour is taken from its committed docs, captures and
assertion matrix. Those are the same artefacts the parity gate itself uses.

---

## 3. Matrix A — every old UI surface (35 captures)

Legend — **implemented**: reachable new surface with a passing Playwright/Vitest/Rust assertion for the
old capture's function. **partial**: surface exists but old function is missing in kind (not merely
cosmetic). **missing**: no reachable surface (a built-but-unmounted component counts as missing).
**dropped**: deliberate decision recorded in `PARITY.md:123-134` or `DECISIONS.md`.

| # | old capture (`scraplibrary/docs/img/`) | what the old capture asserts | new status | where it is now | new capture/assertion | what is missing | owner |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `ide-home` | Start column, open-folder/create-sample, Recent workspaces, RECEIPTS strip (create/verify workspace, verified row), "Start from the library" cards, repo/library/setup footer | **implemented** (2026-12-03, B8.11) | `components/home/HomeView.tsx` over the real `receipt_*`, `library_*`, `clone_create` and scaffold/vend/workspace routes (contract revision 19); `e2e/gaps.home-search.spec.ts` 9/9 in Chromium+WebKit (asserts the exact receipt/scaffold/clone request bodies, axe 0, keyboard); captures `docs/evidence/b8.11/ide-start.{png,aria.txt}`, `ide-start-dialog`, and the refreshed `docs/evidence/parity/ide-home.{png,aria.txt}` | B6: recent workspaces, 5-step checklist, stat chips, recent, setup, previous sessions; B8.10 artefact; **B8.11**: receipts strip (create + verify with the engine's verdict, accepted/withheld/mismatch detail), library starter cards from real facets/entries, clone-repository dialog, open-library action, intent→project Start (scaffold / vendor / register+scaffold sample, then open the workspace), honest loading/unconfigured/error/empty states | no *separate* "create sample" scaffold template beyond the register+scaffold sample flow (stated in `docs/gaps-home-search.md` §1/§6) | — (B8.11) |
| 2 | `ide-projects` | Projects rail (Projects/Clones/Scrapbooks/Runs), project detail Status/Checks/Artifacts, Open folder/Build/Check/Test/Refresh, scraps in project, bottom dock Problems | **implemented** | `components/projects/ProjectsView.tsx` (Projects/Clones/Scrapbooks tabs) over `/v1/projects`, `/v1/clones`, `/v1/scrapbooks` (contract revision 17); `e2e/b8.projects.spec.ts` both browsers (aria, axe 0, keyboard, confirmed commands); capture `docs/evidence/b8.7/ide-projects.png` | B8.7: rail, project detail Status/Artifacts, build/rebuild/update spec/delete/licence-bundle actions, clone create/pull/delete, native scrapbook catalogue with filter | `Runs` is the existing Jobs activity (linked, not duplicated); no project *test* button (the separate `/v1/checks` job covers check/test and the detail links to Jobs) — stated in evidence §7 | — |
| 3 | `ide-explorer` | OPEN EDITORS, repo root, file tree with language chips, Open folder / Filter files, editor + status, file actions | **implemented** | `components/Sidebar.tsx` + `ContextMenu` + `EditorWorkspace`; `e2e/b8.explorer-search.spec.ts` (context menu, create/rename/delete, aria, axe 0); capture `docs/evidence/b8.3-b8.6/ide-explorer.png` | B8.3: context menu (rename/delete/replace/copy path/reveal), new file/folder, filter box, language chips, bulk rename entry | none for the capture function | — |
| 4 | `ide-library` | Library sidebar (search + Kind/Status/Category counts), result count, table Scrap/ID/Licence/Build/Size, sort, pager | **implemented** | `components/library/LibraryView.tsx`; `library.spec.ts` (9 tests, Chromium+WebKit) | B1: 18/18 library+record tests, axe zero, both browser proxies | (cosmetic only); compare tray and keyboard loop asserted; **B1b** adds the Catalogue/Extras/Repositories navigation, the seven extras indexes (honest unavailable state), the native repository catalogue and the refreshed capture `docs/evidence/parity/ide-library.png` (`e2e/gaps.library.spec.ts`, Chromium+WebKit, axe 0) | — (B1b) |
| 5 | `ide-record` | record banner, identity table, action bar (Use in project, Add to project, Open example, Copy context pack, Evidence inspector, Star), usage snippets, provenance card | **implemented** | `components/library/RecordView.tsx`; `library.spec.ts` record tests; "Use in project" opens the scaffold/vend dialog over the B5 routes, `e2e/b8.projects.spec.ts` (both browsers, axe 0); capture `docs/evidence/b8.7/ide-record.png` | B1 identity/3 tabs/evidence/context; B8.7: **Use in project enabled** (scaffold a new project from the record's pick or vendor it into a folder, both as durable jobs), confirmed-command assertions, dialog axe 0 | "Add to project" is the same dialog's vendor mode (no separate button). **B1b**: the old usage-snippet block **is now ported** — real call sites from `catalog/usage.json` + recorded examples from `catalog/examples.json` in a fourth **Snippets** tab with per-snippet Copy (`docs/gaps-library.md` §4); the parity `ide-record` capture is refreshed | — |
| 6 | `ide-search` | workspace content search: query, include/exclude globs, case/regex toggles, context lines, **Replace in files**, results with line numbers | **implemented** (2026-12-03, B8.11) | `components/SearchSidebar.tsx` over `search_content`/`search_symbols`/`search_paths` + `files_replace`; `e2e/b8.explorer-search.spec.ts` + `e2e/gaps.home-search.spec.ts` (both browsers, axe 0); captures `docs/evidence/b8.3-b8.6/ide-search.png` (refreshed with exclude/regex/context) | B8.4: three modes, include glob, case, phrase/all/any, caps, hit-to-line navigation, replace preview then apply; measured view-model p95 1.67 ms; **B8.11**: exclude glob on content **and** path search (engine `NOT LIKE` translation), regex **content** query through a bounded real-file scan fallback (labelled; never FTS), context lines (0–5, separate `context_before`/`context_after` so highlighting is not shifted), explicit result count, regex mode never sends the FTS term mode; invalid regex is `422 search_query_invalid`; engine `crates/index/tests/gate.rs` + real-binary `crates/engine/tests/index_lsp.rs` coverage | the regex fallback is a capped scan (2,000 files / 32 MiB, `truncated` when cut) rather than an indexed query — documented in `docs/gaps-home-search.md` §3/§6 | — (B8.11) |
| 7 | `ide-quickopen` | dimmed "Go to file" palette, path/workspace rows, key hints | **implemented** | `components/CommandPalette.tsx` + `lib/model/quickOpen.ts`; `b6.spec.ts` "quick open lists recent files…", `shell.spec.ts` quick-open | B6: VS Code fuzzy scorer port, recents, sections, caps | (real-webview not run) | B8.10 |
| 8 | `ide-scm` | SOURCE CONTROL rail: branch + commit box, CHANGES/STAGED CHANGES with Stage all/Unstage all, diff tab with two gutters and per-line selection, Info/Outline inspector | **implemented (gap phase 2026-12-03)** | `components/scm/ScmView.tsx` + `lib/scm/model.ts`; **13** `/v1/git/*` routes (B8.1 + gap phase, contract rev 27: `info`, `lines`, `outline`); `e2e/scm.spec.ts` + `e2e/gaps.scm-lines.spec.ts` (Chromium+WebKit, axe 0, keyboard S/U/D + Space/Escape, discard dialogs, branch switch, inspector); committed captures `docs/evidence/b8.1/ide-scm-{chromium,webkit}.png` and `docs/evidence/parity/ide-scm.{png,aria.txt}`; engine `crates/engine/tests/git.rs` (14) + core `crates/core/src/git.rs` (25) | the old inspector pane showed workspace facts; this one is the per-file Info/Outline the SCM row specified (Info: path/status/language/size/stats/encoding/split; Outline: LSP `documentSymbol` with the tree-sitter route as fallback). No multi-file line selection, no three-way conflict editor, and partial discard of a wholly deleted file stays a hunk action (stated in `docs/gaps-scm-lines.md` §6) | B8.1, gap phase |
| 9 | `ide-debug` | Debug dock: transport toolbar, Launch/Attach tabs, call stack, source, scopes/variables, watch, breakpoints, protocol output | **implemented** | `components/dap/DebugView.tsx`; `debug.spec.ts` **12 tests × 2 browsers** (B4 + B4b + B4c + B4d: setVariable, exception filters/conditions, function breakpoints, launch.json import, F2 inline editors, attach tab + process picker, source pane, source-pane breakpoint editing/log points/run-to-cursor/inline values; axe 0); DAP crate 76 tests (fake matrix + conformance) and the opt-in real debugpy run (setVariable + exception filter); engine `crates/engine/tests/dap.rs` 12 + 1 ignored daemon test (attach browser/pid attach + B4d run-to-cursor/inline-values/log-point journeys); refreshed capture `docs/evidence/parity/ide-debug.{png,aria.txt}` | B4: 16 `/v1/dap/*` routes, fake-adapter matrix, debugpy real run, axe/keyboard. B4b: 4 more routes (setVariable/exception/function breakpoints/launch import), the matching UI, conditional+hit-count editing, typed `startDebugging` refusal, `runInTerminal` real-daemon e2e — [`docs/gaps-dap.md`](gaps-dap.md). B4c: `GET /v1/dap/processes` + attach tab/process picker, adapter-specific pid spelling, source rendering (`source_reference`, read-only file route, clickable path), exception-filter condition editing + per-workspace persistence — [`docs/gaps-debug-attach.md`](gaps-debug-attach.md). B4d: source-pane breakpoint editing (F9/line marker, inline condition/hit/log fields), log points in the console, engine run-to-cursor (temporary verified point + real outcome) and DAP inline values — [`docs/gaps-dap-source.md`](gaps-dap-source.md) | Windows protected-process arch unknown; real CodeLLDB attach now covered end-to-end (lldb-dap attach shape config-tested only); dlv session blocked by no Go toolchain on the host; inline values stay adapter-provided (no installed real adapter advertises them); bounded 256 KiB source read; run-to-cursor needs a verifiable source breakpoint (no DAP runToCursor request); inline values are adapter-provided (all recorded in `gaps-debug-attach.md` §6 and `gaps-dap-source.md` §7) | — |
| 10 | `ide-agents` | Agents rail, Chat/Review/Changes tabs, transcript with thought/tool/plan cards, composer, permission cards, MCP status | **implemented** | `components/agent/AgentPanel.tsx` (Chat / Review / Changes); Review = `/v1/agents/review` snapshot + `/v1/agents/review/hunks` accept/revert with the heuristic attribution; Changes = terminal presets, MCP wiring trust dialog + writer, history/resume/replay, adapter install, receipt bridge, and the old Receipts/MCP sections; `e2e/b8.8.agents.spec.ts` 6/6 Chromium+WebKit (aria, axe 0, recorded command bodies); capture `docs/evidence/b8.8/ide-agents.png`; engine `crates/engine/tests/agents_workflow.rs` 9/9; `docs/scaffold-b8.8-evidence.md` | B8.8: three tabs, per-hunk accept/revert, MCP trust dialog + project writer, history/resume (`session/load`; replay refusal), pinned adapter install, receipt-bridge draft | new B8.8 wire types are route-tested, not golden-pinned; preset launch from the launcher does not append `--mcp-config` (evidence §7) | — |
| 11 | `ide-agent-queue` | queue strip above composer: counts, drain-stopped state, edit/retry/send-now/remove, Queue button | **implemented** | `AgentPanel.tsx:551-680`; `agent.spec.ts` first test | 8 queue routes in contract; queue strip asserted | (real adapter turn untested by design) | — |
| 12 | `ide-panel-output` | bottom dock Output with channels (Jobs/Tasks/Tests/Engine log/Shell log), tracked job log | **implemented** | `components/dock/Dock.tsx` + `b5/TasksPanel.tsx` OutputPanel; `b5.spec.ts` dock test | B5: Tasks/Tools/Output/Debug dock | output channels beyond the job log (engine log/shell log channels) | B8.2 |
| 13 | `ide-panel-problems` | Problems dock: Check/Tests/Clippy tabs, diagnostics with code/source/path:line, counts | **implemented** | `components/b3/ProblemsView.tsx` merges LSP (`lsp.diagnostics`) + check rows, source/severity filters, row navigation, and a `problems` dock tab; `e2e/b8.lsp-editor.spec.ts` (fake-LSP journey, aria, axe 0); capture `docs/evidence/b8.3-b8.6/ide-panel-problems.png` | B8.5: rust-analyzer rows merged beside cargo check, counts, filters, click opens the editor at the line | — | — |
| 14 | `ide-panel-terminal` | bottom dock Terminal tab with shell tab/tag, prompt, exit status | **implemented** | `components/terminal/TerminalDock.tsx` mounted as the shared dock tab (`AppShell.tsx`); tab strip/tags/status, per-pane diagnostics, transcript save; capture `docs/evidence/b8.2/ide-terminal-*` | B8.2: `e2e/terminal.spec.ts` both browsers (16/16), axe 0, keyboard; `docs/scaffold-b8.2-evidence.md` §4 | old shell-log/engine-log output channels stay separate (B5 Output) | — |
| 15 | `ide-receipts` | Receipts rail filter with counts, list rows with verdict/id/time/workspace/evidence/signature | **implemented** | `components/receipts/ReceiptsView.tsx`; `receipts.spec.ts` 5 tests | B2: 18 receipt routes, real chip counts, three facts, axe/keyboard | (OS keychain deferred; UI file-store is labelled) | B2b |
| 16 | `ide-receipt-detail` | five sections (Claim/Evidence/Provenance/Baseline/Verdict), actions, three facts, gate accepted | **implemented** | `components/receipts/ReceiptDetail.tsx` | B2: detail + fail captured, keyboard journey | receipt-view TS types mirrored by hand, not generated (B2b) | B2b |
| 17 | `ide-receipt-fail` | contradicted receipt, NOT VERIFIED banner with "why / what would verify", both sides, gate NOT accepted | **implemented** | `ReceiptDetail.tsx` + `lib/receipts/view.ts` | B2: fail capture asserts no acceptance claim | (B2b follow-ups as above) | B2b |
| 18 | `ide-menu` | File menu with accelerators and disabled reasons; File/Edit/Selection/View/Go/Run/Terminal/Help bar | **partial (native, model-captured in B8.10)** | native Tauri menu rebuilt from the keymap (`src-tauri/src/menu.rs`, B6); committed model capture `docs/evidence/parity/ide-menu.{png,aria.txt}` = the Settings → Keys table the menu is built from (B8.10) | Rust menu/accelerator tests (`menu.rs`) + the in-app keymap table assertion + the B8.10 model capture; the OS menu itself cannot be photographed by Playwright, and the reason is recorded in `docs/parity/REPORT.md` | 8 old menus vs 48 `CommandId`s; **gap phase 2026-12-03:** the native menu table is now 42 command items over the full 48-command vocabulary (one entry per command, every item bound, every accelerator unique) and the Keys table is its live model; the real-window menu was still never exercised (B6 §7.5; real-webview `[NOT RUN]`, `docs/parity/WEBVIEW-A11Y.md`) | B6b / B8.10 (model captured; real-window open) |
| 19 | `ide-palette` | Commands palette with descriptions and live chords, counts, key hints | **implemented** | `CommandPalette.tsx`; `b6.spec.ts` + `shell.spec.ts` palette tests | B6: 46-command vocabulary, live chords, sections; **gap phase 2026-12-03:** 48 commands / 56 bindings, every command reachable and bound | (native menu echo proven in Rust only) | B6b |
| 20 | `ide-tab-menu` | tab context menu: Close/Close others/Close to the Right/Close all/Save/Split right/Split down/Copy path/Reveal in Explorer | **implemented** | `components/editor/EditorWorkspace.tsx` + `ContextMenu` (ARIA menu, right-click + Shift+F10); `e2e/b8.lsp-editor.spec.ts`; capture `docs/evidence/b8.3-b8.6/ide-tab-menu.png` | B8.6: the ten items, close-others leaves one tab, axe 0 | — | — |
| 21 | `ide-split` | two editor panes, each with its own tab strip and active tab | **implemented** | `lib/model/splits.ts` + reducer `split/*` + `EditorWorkspace` per-pane `Tabs`; persisted `codedon:editor-split/v1`; `e2e/b8.lsp-editor.spec.ts`; capture `docs/evidence/b8.3-b8.6/ide-split.png` | B8.6: split right/down, two tab strips, distinct-active-tab invariant, Vitest model cases | layout persisted in webview storage, not `desktop.json` (stated) | — |
| 22 | `ide-settings` | Settings tab: 7 section tabs, settings search, appearance controls | **implemented** | `components/settings/SettingsView.tsx` (7 sections, schema-driven) | `b6.spec.ts` settings test | **gap phase 2026-12-03:** Settings → Keys is the full keybinding editor (categories/`when`/unbound/search/recorder/conflict inspector/import-export, `docs/gaps-keymap.md`); (settings-reader seam unwired, B6 §7) | B6b |
| 23 | `ide-settings-search` | search across sections, "1 matching row across sections", open section | **implemented** | same; `b6.spec.ts` "searches the catalog and opens the matching section" | `@modified/@scope/@section/@id` filters, count wording | — | — |
| 24 | `ide-settings-about` | Version/Engine version/Commit/Data directory/Licences/Doctor | **implemented** | `AboutDialog.tsx` + About section; `b6.spec.ts` About + licences + doctor | update status honest `unconfigured` | update channel/button (B7) | B7 |
| 25 | `ide-highlights` | compiled-in syntax highlighting (keywords/strings/numbers/types), minimap, folding | **implemented** | CodeMirror 6 static + lazy grammars (`lib/editor/extensions.ts`), folding; token-colour assertion + capture `docs/evidence/b8.3-b8.6/ide-highlights.png`; outline panel; **minimap landed 2026-12-03** (`lib/editor/minimap.ts`, capture `docs/evidence/gaps-minimap/ide-minimap.png`) | B8.6: Playwright computes keyword vs identifier colours and asserts they differ; `e2e/b8.lsp-editor.spec.ts`; axe 0 | **minimap drop retired** (first-party canvas, no dependency, `aria-hidden`; `editor.minimap` switch + command — `docs/gaps-minimap.md`) | — |
| 26 | `ide-bulk-rename` | Bulk rename modal: find-and-replace/pattern/case/prefix-suffix, preview counts, per-row current/new/status, blocked Apply | **implemented** | `components/Sidebar.tsx` dialog over `lib/model/bulkRename.ts` (rustyfiles port) + engine `POST /v1/files/rename_batch` (swap-safe plan, rollback); Vitest 18 model cases; `e2e/b8.explorer-search.spec.ts`; capture `docs/evidence/b8.3-b8.6/ide-bulk-rename.png` | B8.3: four modes, per-row errors, N of M can be renamed, Apply gated; engine re-validates and requires `confirm:true` | — | — |
| 27 | `ide-tools` | Tools rail (Floorplan, Rust Anything, REA, convert/formats/MCP connect), cards with version/licence/status, console with last runs | **implemented** | `components/b5/ToolsView.tsx` etc.; `b5.spec.ts` 6 tests | B5: 4 tool cards, consent, convert, recipes, scan, dock | real tool binaries detection-only on the measuring host (B5 §8) | B5b |
| 28 | `ide-terminal-agents` | tagged agent terminal tab with dot+status word, AGENTS strip, attention prompt, Alt+N | **implemented** | tagged agent tabs (dot+status word+`declared`/`derived`), the **AGENTS strip** under the tab strip (rows + needs-you button), one deduped notice + `notification_show` per tab/status while unfocused (now tested end-to-end through the bridge: exactly one attention and one exited raise, no poll storm), and **Collect receipt…** on an exited agent tab (draft via `/v1/agents/receipt-draft` over the captured mirror); updated capture `docs/evidence/b8.8/ide-terminal-agents.png`; `e2e/b8.8.agents.spec.ts` AGENTS-strip test both browsers; `e2e/terminal.spec.ts` 26/26 both browsers (13 tests) | B8.8: AGENTS strip, deduped attention/exited notifications, receipt bridge | side-list `Alt+Shift+↑/↓` navigation **closed** in the terminal-app follow-up (`docs/gaps-terminal.md`); the real OS toast in the actual Tauri window is not photographed (bridge records `notification_show`; gate-4 real-webview `[NOT RUN]`) | — |
| 29 | `ide-terminal-launcher` | + menu: new terminal, Agents (detected versions), Apps TUI catalogue, recent sessions, custom argv | **implemented** | the launcher's Agents rows come from `GET /v1/agents/presets` (interactive CLI, detected version/path or the missing reason) plus the documented resume rows (`claude --resume`, `codex resume`, `opencode --continue`); argv is the engine's exact array (terminald minor-4 `exec-argv-v1`; no shell line is built) and the same array is persisted for Relaunch; **the follow-up**: the engine projects the exact `launch_argv` (resolved shim) and appends the documented `--mcp-config <abs>` only when the project `.mcp.json` is wired — shown verbatim in the row and launched verbatim, with a detection-cache line and a Refresh button; updated capture `docs/evidence/b8.2/ide-terminal-launcher.png` and parity capture; `e2e/terminal.spec.ts` launcher + wired-injection tests (both browsers); Vitest `presetLauncherRows`/`presetResumeRow` | B8.8: preset path + documented resume rows, quoted argv; follow-up: exact argv, wired MCP injection, cached detection | no injected flag is invented for any other CLI (unit + engine-tested) | — |
| 30 | `ide-terminal-live` | daemon session reattached after app restart, earlier output kept | **implemented** | persisted layout + restore prompt match by stored `term-<ULID>`; the attach snapshot paints the earlier output; capture `docs/evidence/b8.2/ide-terminal-live.png` | B8.2: e2e reattach test (same id, earlier output, both browsers) + step-9 survive test rerun (`docs/scaffold-b8.2-evidence.md` §3) | none for the capture's function | — |
| 31 | `ide-terminal-inbox` | "Sessions that need you" modal: blocked/exited rows, Reattach / Open last output | **implemented** | `lib/terminal/session.ts` inbox model over declared status then host facts; badge + modal with Focus/Reattach/Open last output; capture `docs/evidence/b8.2/ide-terminal-inbox.png` | B8.2 e2e inbox test; Vitest inbox/badge cases; follow-up: the notification dedupe the old inbox relied on is now ported and E2E-tested through the bridge | the OS toast itself is not photographed (bridge only; gate-4 `[NOT RUN]`) | — |
| 32 | `ide-terminal-paste-guard` | modal "Run these N pasted lines?" with numbered lines, control chars as pictures, Cancel/Send, focus rules | **partial** | `lib/terminal/pasteGuard.ts` + `window.confirm` in `TerminalPanel.tsx:205-215` | Vitest for the judge (step-9 evidence); no UI capture, component unmounted | the real modal, line rendering, Cancel-focus, scope text | B8.2 |
| 33 | `ide-terminal-restore` | "Restore terminals?" modal: per-tab Reopen/Resume/Relaunch/Skip, Not now, persisted-layout honesty | **implemented** | `lib/terminal/layout.ts` record + `restorePlan`; prompt offers Reattach/Reopen/Resume/Relaunch per row, "processes are gone" banner, Not now; capture `docs/evidence/b8.2/ide-terminal-restore.png` | B8.2 e2e two restore tests; Vitest 10 layout tests | layout is webview-persisted (`codedon:terminal-layout/v1`), not `desktop.json` — stated in the evidence | — |
| 34 | `ide-terminal-restore-scrollback` | restored scrollback above a fresh prompt | **implemented** | bounded raw tail (256 KiB/tab, 1 MiB total, line+surrogate-safe cut) replayed before the fresh prompt on Reopen; agent/alt-screen skips with reasons; capture `docs/evidence/b8.2/ide-terminal-live.png` | B8.2 e2e reattach/reopen test; Vitest tail-budget/skip/round-trip tests | the pane receives no alt-screen flag from the shell event channel yet, so that skip is only applied to records carrying the flag (stated) | — |
| 35 | `ide-terminal-side-tabs` | automatic vertical side list over 8 terminals, Alt+Shift+1..9 | **implemented** | `resolveTabLayout` auto→vertical at 7+ tabs or <720 px; side rows with dot/status/active and accessible names (label + kind + status word); `Alt+1…9` switching and **`Alt+Shift+↑/↓` selection + DOM focus** (wrapping, no conflict with the digit chord); capture `docs/evidence/b8.2/ide-terminal-side-tabs.png` | B8.2 e2e eight-terminal side-list test + the follow-up arrow-chord test (both browsers); Vitest layout/side-row/`sideListTarget` cases | none for the capture's function | — |

**Counts: 13 implemented, 9 partial, 13 missing, 0 intentionally dropped among the 35.** The 35 old
captures are the no-cut list; none may be replaced by "a similar surface" without the record below.

---

## 4. Matrix B — old engine / terminal / agent / library capabilities

| old capability | old evidence | new status | new evidence / where | remaining gap | owner |
| --- | --- | --- | --- | --- | --- |
| 173 routes (164 API + 9 static): health, status, engine, doctor, help, overview, workspaces, projects, repos/clones, scrapbooks, files, git, tasks, jobs, sandbox, workflows, receipts, library, LSP, security, convert, MCP, agents, ACP, watch, check, search, code index | `rust-engine.md:179-965`, `:1263`; `research-market-wedge.md:365` | **implemented (2026-12-03; named replacements)** | 259 templates at revision 25 (`contract/v1/golden/Routes.json`): the families at the original audit plus status/engine/overview/connect/help and the read-only `/v1/watch` index; the earlier family gaps (git, projects, repos/clones, scrapbooks, file extras, LSP depth, agents extras, terminal control) landed in B8.1–B8.8; `docs/gaps-api-families.md` | no scriptable `watch/start|stop|events|list` (replaced by `/v1/watch` + `/v1/events`), no `/api/doctor` route (`codedond doctor` stays the probe), no static studio UI (the webview is the replacement); see §5.1 | — |
| Health/doctor/status/overview/help/connect | `rust-engine.md:189-194` | **implemented (2026-12-03)** | `/v1/status`, `/v1/engine`, `/v1/overview`, `/v1/connect`, `/v1/help` + `/v1/help/{topic}` (schema revision 25) with real engine/workspace/capability data, honest `null` overview counts, the embedded nine-topic Help catalog and no token exposure; Help activity + `ide-help` capture; route tests in `crates/engine/tests/api_families.rs`; `docs/gaps-api-families.md` | — (watch stays replaced, see below) |
| Workspaces (register/trust/open/close, 50 cap, realpath dedupe) | `rust-engine.md:195-196` | **implemented** (single-user) | 6 workspace routes; steps 5–6; `b6.spec` home/workspace | tenancy scoping intentionally dropped (PARITY:127-128) | — |
| File browser/editor IO: roots, list, read, write, mkdir, rename, rename_batch, delete, replace, find | `rust-engine.md:211-218` | **implemented** | 10 file routes: list/stat/read/write/rename + mkdir/delete/replace/rename_batch/find (revision 16, B8.3) | explorer action UI; see `docs/scaffold-b8.3-b8.6-evidence.md` | — |
| Editor: buffer, save/conflict, encoding, IME, folding, find, highlight, multi-cursor, splits, tab menu, minimap, outline, breadcrumbs | `gpui.md:1984-2358`, `:4390-4428`; captures `ide-explorer/highlights/split/tab-menu` | **implemented** | CodeMirror 6 (step 7) + B8.6 splits, tab menu, breadcrumbs, outline, highlight token assertion + the first-party minimap (`docs/gaps-minimap.md`) | minimap: first-party canvas landed 2026-12-03 (T1 only, off above 2 MiB/150k lines, `editor.minimap` switch + `editor.minimap.toggle`) | — |
| Git: status/diff/log/branches/hunks (GET/POST)/stage/unstage/commit/checkout + SCM panel + hunk **and per-line** staging + Info/Outline inspector | `gpui.md:3966-4065`; `rust-engine.md:219-225` | **implemented** | 13 `/v1/git` routes on `codedon-core::git` (argv-only, no libgit2/shell), typed refusals + `base_sha256` stale guards, `git.changed` event, SCM panel + hunk and line staging + `git_info`/`git_outline` (gap phase); real-repo engine tests + core unit tests + Playwright captures; the gap phase is documented in `docs/gaps-scm-lines.md` | no blame/history graph, no push/pull/fetch (repos remain B8.7), no three-way conflict editor; see `docs/gaps-scm-lines.md` §6 | — |
| Check/Problems (cargo check/test/clippy, diagnostics cap, 30 s cache) | `rust-engine.md:201`; `gpui.md:2396` | **implemented** | 3 `/v1/checks` routes + Problems panel (B3) + B8.5 LSP merge/filters/dock tab | — | — |
| LSP: 11-server registry, status/config/import, sync, complete/hover/definition/references/symbols/format/diagnostics, rename(+apply), code-actions(+apply), signature, inlay-hints, workspace-symbols, semantic-tokens | `rust-engine.md:264-267` | **implemented (B8.5b)** | **15 `/v1/lsp` routes**: the 8 B8.5 routes + `workspace_symbols`, `inlay_hints`, `semantic_tokens`, `GET/PUT config`, `config/import`, `config/detect`; the generic table also answers `codeLens` and takes a selection `range` for `codeAction`; CM6 inlay-hint/semantic-token overlays, workspace symbol picker, selection code-action menu, Settings → Language servers table/JSON/import, persisted `<data>/lsp.json` enable/path/args/init-options layer — `docs/gaps-lsp.md` | semantic-token deltas/range and inlay-hint acceptance remain; code-lens UI + `workspace/executeCommand`, signature-help UI, pull diagnostics and workspace-scoped config landed in `docs/gaps-lsp-remaining.md` | — |
| Workspace search (regex walk, 500 matches, context, replace-in-files) + code index (FTS5) + files/find | `rust-engine.md:210`, `:234-237` | **implemented (FTS semantics documented; B8.11 adds exclude/regex/context)** | content/symbol/path search + `files/replace` + `files/find` (revision 16) and the Search activity UI (B8.4); revision 19 adds `exclude_glob` on content/path search, a bounded real-file **regex** content fallback (`codedon_index::Indexer::search_content_regex`), and `context_lines`/snippet context (B8.11); `crates/index/tests/gate.rs` + real-binary `crates/engine/tests/index_lsp.rs` | content search is FTS5 for terms/phrase/include/case-on-snippet; regex is the documented **bounded scan** (2,000 files / 32 MiB, `truncated` reported), not indexed; replace still regex | — (B8.11) |
| Watch (start/events/stop/list long-poll) | `rust-engine.md:238` | **replaced + indexed (2026-12-03)** | core watcher + `/v1/events` SSE with replay/gap (step 5); `GET /v1/watch` (schema revision 25) reports the watcher roots/status/gaps and the event-ring state, and says explicitly that the old scriptable family is replaced (`scriptable.{start,stop,events,list} = false`, `subscriptions.supported = false`); route tests in `crates/engine/tests/api_families.rs`; `docs/gaps-api-families.md` | no scriptable `watch/start|stop|events|list` and none planned: the authenticated SSE stream is the subscription mechanism | — (indexed; no cut) |
| Tasks detection/run (2 routes) | `rust-engine.md:225-226` | **implemented** | `/v1/tasks`, `/v1/tasks/run` + B5 UI | — | — |
| Durable jobs (list/get/cancel/retry, log, phases, interrupted) | `rust-engine.md:227-228`, `:712` | **implemented+** | 5 routes; six-phase state machine, recovery, log cap/redaction (B3) | retention/orphan reaping still owed (B3 §8.2) | B3b |
| Sandbox stage engine (status/probe/stage/list/get/delete/discard/refresh/diff/apply) | `rust-engine.md:239-249` | **implemented+** | 9 `/v1/stages` routes, measured probes, apply/rollback (B3); Changes activity | no `/sandbox/status` backend row equivalent (probe carries the tier); stage apply 6.9 s vs 2 s budget | B3b |
| Workflows (definitions/run/runs/get/cancel, receipts) | `rust-engine.md:258-262` | **implemented+** | 7 routes, workflow/2 DAG/gates/resume/receipt (B3); **2026-12-03**: the two cross-phase route executors now execute — `receipt.seal` seals the run's owned receipt/2 through the B2 store (minisign + signed DSSE, idempotent, sealed digest in the run timeline/receipt, typed `receipt_inputs_missing` without receipt inputs) and `library.verify` runs the B1 verification for the configured root/entry set and fails the step on problems — plus cooperative cancel of an executing run; **2026-12-03 (workflow evidence)**: a run now cites its own executed steps as B2 evidence — a new `workflow` imported source (T2 for engine-run command/tool/check steps, T3 for product route/notify steps) auto-collected by `receipt.seal` with typed refusals for skipped/failed steps, missing logs/artifacts and a bounded, redacted, digest-bearing record; derived verdict follows the step outcomes; `crates/engine/tests/workflow_routes.rs`, [`docs/gaps-workflow-executors.md`](gaps-workflow-executors.md), [`docs/gaps-workflow-evidence.md`](gaps-workflow-evidence.md) | nothing skipped for these route ids; a run cannot turn its own steps into evidence (closed 2026-12-03 by [`docs/gaps-workflow-evidence.md`](gaps-workflow-evidence.md): the `workflow` B2 source + tier decision, auto-collection in `receipt.seal`, timeline citations and receipt-detail citations; honest remainder in its §8) | — |
| Receipts (receipt/1, verdict engine, collect/verify/export, CLI exit codes) | `rust-engine.md:263` | **implemented+** | 18 routes, receipt/2 + receipt/1 reader, DSSE/minisign/SVR, 101 crate tests (B2) | OS keychain, computer-use driver, generated receipt-view types | B2b |
| Library (322 entries, ranker, facets, records, context, evidence, bundles, formats, report, copy, verify, MCP tools, scaffold/vend, **extras indexes, usage snippets, repo scraper**) | `rust-engine.md:195-218`; `library` docs; `tools/scraplibrary.py` | **implemented (B1b)** | 20 `/v1/library` routes, byte-identical report, 11 MCP tools (B1); scaffold/vend routes (B5); **B1b** adds the seven extras indexes (`/v1/library/extras[/{id}]`), the record usage snippets and the native repo scraper (`/v1/repos/index*`) — 238 route templates at revision 20 — plus the Library Extras/Repositories surfaces; `docs/gaps-library.md` | `library.db`/content full-text not built; extras are presentation and outside `catalog_digest`; the old four-phase `reposcrap` policy is not reproduced (evidence §6) | — (B1b) |
| MCP server (old: dual-era, verify expected 21/5/4; v2 fmt proxy + repo + terminal tools) | `mcp-server.md`; `rust-engine.md:270`; B1 evidence | **implemented (B1b; terminal control 2026-12-03)** | **62 tools / 7 resources / 7 templates**, digest-pinned, `codedon-mcp/6`; **11 terminal tools** — `list/read/send/wait` (B8.2) + `create/split/rename/focus/resize/close/transcript` (2026-12-03), argv-only and trust-gated, calling the existing `/v1/terminal/*` routes; B8.7 scaffold/vend/repo tools; **B1b** the whole `fmt_*` family (driven through the real `fmtmcp` sidecar) + `library_extras` + `repo_index`/`repo_index_search`; only the protocol-level refusals remain; real stdio round trips in `crates/engine/tests/mcp_tools.rs` (62 tools) and `crates/engine/tests/mcp_terminal.rs` (typed-unavailable/trust/argv gates + an `#[ignore]` real-daemon journey); tool table in `docs/mcp-server.md`, phase record in `docs/gaps-mcp-terminal.md` §1–§4 | the declared surface is still narrower than the old 21/5/4 probe expectation in the accepted direction; no resource subscriptions by design | — (B1b + terminal follow-up) |
| ACP engine: status/adapters/install, sessions/prompt/events/permission/cancel/restart, history/resume, diff/apply, queue/outbox, review/hunks, agents config/mcp | `rust-engine.md:276-285`; `agents.md:358-486` | **implemented** | 35 `/v1/agents` routes (23 step-10 + 12 B8.8): queue (8), permissions, diff/apply/discard, harnesses/probe/tiers/limits, presets, MCP wiring + config writer, review + per-hunk accept/revert (one parser/ids with `/v1/git/hunks`), adapters/install, history/session-history/resume, receipt draft; 9 real-binary tests (`crates/engine/tests/agents_workflow.rs`) + step-10 suite + the follow-up install-as-job matrix (fake npm, failure, cancel, opt-in real npm) | **closed in the terminal-app follow-up**: install is now a durable `adapter_install` B3 job with log/cancel/retry; resume needs the adapter to advertise `session/load`; replay documented-refused (no stored prompt texts); new types not golden-pinned (`docs/gaps-terminal.md`) | — (B8.8 + follow-up) |
| Agent terminal workflow layer: preset detection/launch, TUI app catalogue, tagged tabs + status model, resume matrix, tab ergonomics, restore, receipt bridge, MCP supervision | `agents.md:90-142`, `:144-234`; `gpui.md:2969-3158` | **implemented (all named §7 follow-ups closed)** | 8-preset catalogue with bounded detection **and a 60 s cache + explicit refresh**, MCP wiring snapshot + project writer (merge/backup/secret refusals), documented resume matrix, launcher preset/resume rows with the **exact `launch_argv` and the documented wired `--mcp-config <abs>` injection**, AGENTS strip + deduped attention notifications (bridge-E2E), receipt-bridge draft, persisted history/resume; terminal status/inbox/restore were B8.2; `docs/gaps-terminal.md` | honest remainder: a real OS toast in a real Tauri window and a real npm network install are the `[NOT RUN]`/operator gates; detection cache is process-local (60 s, one snapshot) | — (follow-up) |
| Terminal daemon: durable PTYs, snapshots, reattach, recording, multi-client, declared status (OSC 7501), needs-you inbox, transcripts, 47-check survive proof | `terminald.md`; step-9 evidence | **implemented, app-integrated** | vendored `terminald` protocol minor 4; 35 lib + 4 bin + 3 integration daemon tests; 54 terminal-crate tests; survive proof rerun 2/2 (122.65 s); the dock panel mounts; engine exposes 11 control routes; captures `docs/evidence/b8.2/*`; the follow-up adds the **actionable no-daemon state** (exact reason + one-click start via the same bounded resolver/staged spawn), and the terminal build-gap phase adds the **real in-process PTY fallback** (vendored `terminald` session; `backend: in-process`, explicitly not durable) with one-click start preserving live fallback panes (`docs/gaps-terminal-fallback.md`) | AGENTS strip/OS attention toasts, alt-screen flag from the shell event channel, receipt bridge (B8.8); in-process sessions are not durable, not multi-client and have no `attention` heuristic — stated in `docs/gaps-terminal-fallback.md` §1 | — (follow-up) |
| Terminal control API (12 HTTP routes + `codedon-gpui terminal` CLI + env injection) | `terminal-control.md:80-393` | **partial (routes + MCP done)** | 11 engine routes (schema revision 14: create/split/rename/focus/resize/transcript included), **11 MCP terminal tools** (2026-12-03 — the four agent verbs + the seven control verbs, argv-only/trust-gated; `docs/gaps-mcp-terminal.md`), workspace tag + auth + honest unavailable; see `docs/scaffold-b8.2-evidence.md` §2 | no operator CLI subcommand equivalent; no `CODEDON_TERMINAL_*` env injection (B8.8) | B8.8 (CLI/env) |
| Terminal UX (paste guard, restore, side tabs, live, inbox, launcher, agents) | 7 captures; `gpui.md:2435-2860`, `:2639-2723` | **implemented** | all seven surfaces are mounted and captured under `docs/evidence/b8.2/`, and B8.8 updates the two agent captures under `docs/evidence/b8.8/`; 26/26 terminal Playwright tests in Chromium+WebKit, axe 0; the follow-up closes the side-list `Alt+Shift+↑/↓` navigation, the launcher's exact wired argv, the deduped notification E2E and the one-click daemon start; `e2e/terminal.spec.ts` is 13 tests × 2 browsers | AGENTS strip/attention notifications/receipt bridge landed in B8.8; side-list arrow navigation landed in the follow-up (`docs/gaps-terminal.md`) | — (follow-up) |
| Settings/keymap/menu/palette (87 default bindings, menu bar, tooltips, MRU tab switcher) | `gpui.md:1269-1354`, captures `ide-menu/palette/settings*` | **implemented (gap phase 2026-12-03)** | B6: settings JSONC + schema, command ids, native menu, palette/quick-open, 276 Vitest; **B8.11**: the global MRU tab switcher (`Ctrl+Tab`/`Ctrl+Shift+Tab`, `codedon:tab-mru/v1`); **gap phase 2026-12-03**: **48/48 commands bound with 56 defaults** in global/editor/search/terminal scopes, 0 conflicts and 0 unbound, a 16-entry platform-aware reserved table, a 42-item native menu table, the full Settings → Keys editor (categories, `when`, recorder, conflict inspector, import/export) — [`docs/gaps-keymap.md`](gaps-keymap.md); `contract/{default-keymap,commands,keymap-vectors}.json` regenerated | 87 → 56 bindings: the old product's 87 covered a larger action set; the new vocabulary is fully bound (the accepted direction). The native menu is model-captured (`ide-menu` in `docs/parity/REPORT.md`), not pixel-captured; real-window accelerators and real WebView2/WKWebView key delivery remain gate-4 `[NOT RUN]` | — (B8.11 closes the switcher; the 2026-12-03 gap closes the bindings/editor) |
| Home/onboarding/Start (intent→project, sample workspace, checklist) | `gpui.md:3422-3468`; `ide-home` | **implemented** (B8.11) | B6 home (recent, checklist, recent files, setup); B8.11 adds the receipts strip (`receipt_create`/`receipt_verify`), library starter cards (`library_status`/`library_search`), clone-repository (`clone_create`), open-library, and the intent→project Start flow (scaffold / vendor / register+scaffold sample → open workspace); `docs/gaps-home-search.md` | no separate static sample-project template: the sample flow registers a chosen folder and scaffolds from the library picks (stated) | — (B8.11) |
| Library extras views (wiki/workflows/corpora/tools/dependencies/app-docs/languages) + repo scraper | B1 no-cut ledger; old rail Surfaces | **implemented (B1b)** | read-only extras routes + Library surfaces; native repo scraper (bounded scan of an owned clone or a registered directory, size/SHA/language/licence + search), no Python; `docs/gaps-library.md` | extras are presentation, not digested evidence; no content index/watcher; old scrape policy phases not reproduced | — (B1b) |
| Accessibility (AccessKit tree, 1,631 desktop tests, WCAG intent) | `gpui.md:375-558`; PARITY:73 | **partial** | Playwright aria snapshots + axe (wcag2a/aa) on every landed spec; keyboard paths | no real screen-reader run (NVDA/VoiceOver), no macOS a11y run; Chromium/WebKit are proxies | B8.10 |
| Packaging/update (MSI 1.1.0, installer tests, signing plan) | `installer.md`, `distribution.md`; PARITY:74 | **missing** | `docs/research/phase-b7-packaging.md` exists; **no B7 evidence file and no B7 commit** | NSIS/MSI, notarized DMG, signed updater, first-run permissions | B7 |
| Windows+macOS matrix | old shipped desktop | **partial** | CI matrix runs engine gates on windows-2025 + macos-14 (B3/B4/B5) | no macOS app launch/build evidence; no real-webview; no release artifact | B7/B8.10 |
| Multi-tenant token/quota layer | `rust-engine.md:204` | **intentionally dropped** | PARITY:127-128; DECISIONS | — | dropped |
| Python engine/worker | `rust-engine.md:97-101` | **intentionally dropped** | PARITY:131 | — | dropped |
| GPUI shell (6,127 KB Rust views) | `gpui.md`; PARITY:129-130 | **intentionally dropped** | Tauri + React (DECISIONS 1) | — | dropped |
| Orca PowerShell computer use / Cua base | PARITY:132-134; DECISIONS 3 | **implemented (native Rust driver, Windows + macOS; 2026-12-03)** | new `crates/computer` (`codedon-computer`): permissive-licensed `windows` + `objc2`/`png` only, UIA tree + semantic patterns (Windows) and AX tree + semantic actions (macOS), GDI/PrintWindow and ScreenCaptureKit/CGWindowListCreateImage screenshots, SendInput/CGEvent T2 behind per-tool consent, typed safety and TCC refusals; ten `/v1/computer/*` routes (schema revision 22) and ten `computer_*` MCP tools; the Inspect activity + `ide-inspect` capture; `docs/computer-use-app.md`, `docs/computer-use-macos.md` | macOS is gated by Accessibility/Screen Recording TCC grants (typed refusals + settings deep links); its *automated* real-window gate needs a signed/notarized candidate and a TCC-seeded self-hosted Mac, so the smoke is `#[ignore]`d manual `[NOT RUN]` here while `macos-14` CI compiles/lints/tests the driver and its permission contract; no vision/grounding model; real WebView2/WKWebView run is gate-4 `[NOT RUN]` | — (computer-use macOS signing/gate follow-up) |

---

## 5. Route/feature parity — 173 old vs 259 new

*Current state (2026-12-03): the new contract has **259 route templates at revision 25**
(`contract/v1/VERSION`; count from `golden/Routes.json`). The paragraph below is the original
2026-12-02 audit and is kept for the record.*

At audit time the new contract had **157 route templates at revision 13**
(`contract/v1/VERSION`; count from `golden/Routes.json`). The old engine documents **173 routes**
(`rust-engine.md:1263`, "the 173-route migrated list") while a contemporaneous research note calls it a
**"164-route Rust engine"** (`research-market-wedge.md:365`); the 9-route difference is not reconciled in
the old docs (static/docs pages are the likely remainder), so exact totals are not comparable and the
gap analysis below is by family and feature. Route counts are also not 1:1 comparable because the
new build adds whole families the old route count never had (stages, DAP, workflow/2, receipt/2,
checks, events replay, documents, recipes, security scan), so the gap list below is **feature-first**.

### 5.1 Old families with no new equivalent (hard gaps)

| old family | old routes (documented) | new equivalent | owning phase |
| --- | --- | --- | --- |
| Git | `GET /api/git/status`, `diff`, `log`, `branches`, `hunks`; `POST /api/git/hunks`, `stage`, `unstage`, `commit`, `checkout` | 10 `/v1/git/*` routes (B8.1, contract rev 15) + SCM panel | — (B8.1 landed; see `docs/scaffold-b8.1-evidence.md`) |
| Projects | `GET/POST /api/projects`, `GET/DELETE /api/projects/<id>`, `rebuild`, `update`, `GET/POST spec`, `download`, `bundle`, `licence-bundle` | 11 `/v1/projects` routes (revision 17, B8.7): durable build job, stored artifact SHA-256, native licence bundle; `crates/engine/src/b8.rs` + `http/projects.rs` | — (B8.7 landed; evidence `docs/scaffold-b8.7-evidence.md`) |
| Repos / clones | `POST /api/repos`, `POST /api/clones`, `POST /api/clones/<name>/{pull,checkout}`, `DELETE /api/clones/<name>` | 6 `/v1/clones`+`/v1/repos` routes (revision 17, B8.7): argv-only git children under `<data>/b8/clones`, one-job clone→project chain; the old repo *scrape* phases are native `/v1/repos/scrap*` (gap phase reposcrap, `docs/gaps-reposcrap.md`) | — (B8.7) + reposcrap gap phase landed |
| Scrapbooks | `POST /api/scrapbooks`, `GET /api/scrapbooks/<id>`, `add`, `import`, `remove`, `DELETE`, `report.md`, `report.pdf`, `bundle.zip` | 10 `/v1/scrapbooks` routes (revision 17, B8.7): native catalogue + report.md + deterministic STORE zip + `codedon-scrapbook/1` import; `report.pdf` is the dated 501 refusal (no renderer) | — (B8.7 landed) |
| File operations | `POST /api/files/mkdir`, `delete`, `replace`, `rename_batch`, `GET /api/files/find`, `GET /api/files/roots` | 5 new `/v1/files` routes (revision 16, B8.3): mkdir, delete, replace, rename_batch, find | roots is the registered-workspace list (`GET /v1/workspaces`); see evidence |
| LSP depth | `GET /api/lsp/status`, `GET/PUT config`, `import`, `sync`, `complete`, `hover`, `definition`, `references`, `symbols`, `format`, `diagnostics`, `rename`, `rename/apply`, `code-actions`, `code-actions/apply`, `signature`, `inlay-hints`, `workspace-symbols`, `semantic-tokens` | 15 `/v1/lsp` routes (8 B8.5 + 7 B8.5b): the generic method table (hover/completion/signature/definition/references/documentSymbol/formatting/codeAction/codeLens), 3 sync verbs, edit preview/apply, workspace_symbols, inlay_hints, semantic_tokens and the config/import/detect surface; persisted per-server config; UI picker/overlays/settings — `docs/gaps-lsp.md` | semantic-token deltas/ranges and inlay-hint acceptance; code lens execution/UI, workspace-scoped config and pull diagnostics landed in `docs/gaps-lsp-remaining.md` |
| Help / status / overview / connect | `GET /api/help`, `/api/help/<id>`, `/api/status`, `/api/engine`, `/api/overview`, `/api/connect` | 6 read-only `/v1` routes (schema revision 25): `/v1/help` + `/v1/help/{topic}` with the embedded nine-topic catalog, `/v1/status`, `/v1/engine`, `/v1/overview`, `/v1/connect`; plus `/v1/watch` as the watcher index | — (landed; `docs/gaps-api-families.md`) |
| Watch (scriptable) | `POST /api/watch/{start,stop}`, `GET /api/watch/{events,list}` | core watcher + `/v1/events` SSE (different consumer); `GET /v1/watch` is the read-only index and reports the scriptable verbs unsupported | — (replaced by design; no scriptable family) |
| Terminal control (separate server) | health/schema/list/read/send/wait/create/split/rename/focus/close/resize | 11 engine proxy routes + 11 MCP tools; Tauri commands for the app | — (B8.2 + 2026-12-03 MCP) |
| Static studio UI / docs | `/`, `/index.html`, `/styles.css`, `/app.js`, `/favicon.svg`, `/docs/<page>`, `/docs/help/<topic>` | webview app (replacement, not gap) | — |
| Tenancy | `--multi-tenant`, `X-Codedon-Tenant`, quota families | none by decision | dropped |

### 5.2 Old families present but materially narrower

| family | old | new | gap |
| --- | --- | --- | --- |
| Files | 9 routes (roots/list/read/write/mkdir/rename/rename_batch/delete/replace + find) | 5 (`/v1/files`, `/stat`, `/read`, `/write`, `/rename`) | no directory create, delete, replace, bulk rename |
| LSP | 21 routes + full GPUI client surface | 15 routes + generic request + editor/menu/settings UI (B8.5 + B8.5b) | semantic-token deltas/ranges and inlay-hint acceptance; code lens execution/UI, workspace-scoped config and pull diagnostics landed in `docs/gaps-lsp-remaining.md` |
| ACP/agents | 17 ACP routes + 5 `/api/agents/*` (detection/MCP/config/review/hunks) | 23 routes, none of adapters/install, history, resume, config, review, hunk decisions | agent panel cannot review or resume |
| Search | regex walk + FTS code index + files/find | FTS content/symbol/path | no UI, no regex/glob/context/replace |
| Terminal | 12 control routes + 7 terminal UX surfaces + daemon | 11 control routes (create/split/rename/focus/resize/transcript added in B8.2), daemon + Tauri commands, dock-mounted panel, 7 captured surfaces | no operator CLI / `CODEDON_TERMINAL_*` env injection (B8.8) |
| MCP | 21/5/4 verify expectation + fmt/repo/terminal tool groups | 62/7/7 declared, `codedon-mcp/6`; terminal + fmt + repo + the ten `computer_*` tools declared | MCP surface narrower in the accepted direction |
| Menu/keymap | 87 bindings, 8 menus, MRU tab switcher | **56 bindings over all 48 commands** (global 50 / editor 4 / search 1 / terminal 1), one native-menu item per command (42 items), **MRU tab switcher (B8.11)**, Settings → Keys editor with conflict inspector and import/export (gap phase 2026-12-03, `docs/gaps-keymap.md`) | command coverage: 87 → 56 for a smaller vocabulary (the accepted direction); real-window menu/key delivery `[NOT RUN]` (gate 4) |
| Home/Start | intent→project, sample workspace, checklist, receipts strip, library cards | checklist/recent/setup only | Start flow and library entry points |

### 5.3 New-only surface (not a gap; supersets)

`/v1/stages` (9), `/v1/dap` (16), `/v1/jobs` (5) with six phases, `/v1/checks` (3), `/v1/workflows` (7,
workflow/2), `/v1/receipts` (18, receipt/2 + dual reader), `/v1/documents` (6), `/v1/events` replay/gap,
`/v1/index` (2), `/v1/recipes` (3), `/v1/security/scan` (2), `/v1/convert` (2), `/v1/terminal` screen
(5), `/v1/recent/files` (1), `/v1/computer` (10, schema revision 22 — it is also a
**new surface**: the Inspect activity and the ten `computer_*` MCP tools; capture
`docs/evidence/parity/ide-inspect.png`, a new-only name outside the 35-old matrix like `ide-start`). These are evidence the rebuild is larger in the engine/verification
dimension while smaller in the surface dimension — exactly the imbalance the old product's no-cut
gate was written to prevent.

---

## 6. Capture parity — old capture → new assertion

> **Superseded 2026-12-03 by B8.10.** The audit below was written before the B8.1–B8.8 phases; its
> matrix and "required new captures" list are kept as the audit trail. The current artefact is
> **`docs/parity/REPORT.md` (35/35)**: one committed capture + aria snapshot per old name under
> `docs/evidence/parity/`, mapped to its asserting spec in `docs/parity/old-captures.json`, gated by
> `tools/parity.ps1` and a Windows+macOS CI job. Every row below that says "none" now has an artefact;
> the only non-pixel capture is `menu` (native Tauri menu, captured as its in-app model).

The old mechanism was a committed PNG per surface plus a **35-entry model assertion matrix** in
`tools/assert-ui.ps1:1431-1449` (each name mapped to an `ide*` assertion kind). The new mechanism is
Playwright tests that assert behaviour, aria snapshots and axe — and **Playwright is configured with
`screenshot: "only-on-failure"` (`playwright.config.ts:36`), so no capture artefacts are committed.**
`docs/evidence/` contains exactly one PNG (`step6/app-window.png`) and the B1 capture-mapping note.
Therefore "has a new capture" below means "has a Playwright assertion that covers the old capture's
function"; pixel/model artefacts are owed by §8.10.

| old capture | new assertion (file:test) | artefact |
| --- | --- | --- |
| home | `b6.spec.ts` recent/checklist/setup | none |
| projects | — | — |
| explorer | `shell.spec.ts` shell + tree + a11y tree | none |
| library | `library.spec.ts` 9 tests | none |
| record | `library.spec.ts` record tests | none |
| search | `shell.spec.ts` quick-open only | none |
| quickopen | `b6.spec.ts` quick open + `shell.spec.ts` | none |
| scm | — | — |
| debug | `debug.spec.ts` 3 tests | none |
| agents | `agent.spec.ts` 4 tests | none |
| agent-queue | `agent.spec.ts` queue test | none |
| panel-output | `b5.spec.ts` dock test | none |
| panel-problems | `b3.spec.ts` diagnostics test | none |
| panel-terminal | — | — |
| receipts | `receipts.spec.ts` list test | none |
| receipt-detail | `receipts.spec.ts` detail test | none |
| receipt-fail | `receipts.spec.ts` contradiction test | none |
| menu | — (Rust menu tests only) | — |
| palette | `b6.spec.ts` + `shell.spec.ts` | none |
| tab-menu | — | — |
| split | — | — |
| settings | `b6.spec.ts` settings | none |
| settings-search | `b6.spec.ts` settings search | none |
| settings-about | `b6.spec.ts` about/licences/doctor | none |
| highlights | — (no colour assertion) | — |
| bulk-rename | — | — |
| tools | `b5.spec.ts` 6 tests | none |
| terminal-agents | — | — |
| terminal-launcher | — | — |
| terminal-live | — | — |
| terminal-inbox | — | — |
| terminal-paste-guard | Vitest judge only | none |
| terminal-restore | — | — |
| terminal-restore-scrollback | — | — |
| terminal-side-tabs | — | — |

**Summary: 19 of 35 old capture functions have some new Playwright assertion; 16 have none; 0 have a
committed new image/model capture.** Old count: 35 PNGs + a 35-name assertion matrix. New count:
54 Playwright test blocks (`*×2` browser projects) and 1 committed PNG.

**Required new captures** (minimum for the parity gate): `projects`, `scm`, `search`, `tab-menu`,
`split`, `bulk-rename`, `panel-terminal`, `terminal-agents`, `terminal-launcher`, `terminal-live`,
`terminal-inbox`, `terminal-paste-guard`, `terminal-restore`, `terminal-restore-scrollback`,
`terminal-side-tabs`, `menu`, `highlights` — plus full-surface captures for the 9 partials
(`home`, `explorer`, `record`, `agents`, `panel-problems`, `search`, `highlight`, `menu`,
`terminal-paste-guard`) and **committed screenshots/aria snapshots** for all 35 so the gate is
inspectable without re-running the suite.

---

## 7. No-cut verdict

### 7.1 Gate evaluation

`PARITY.md:136-146` defines five gates. Only gate 3 (library reachability) passes; gate 5 is this
document. Gates 1, 2 and 4 fail as shown in §1. **The new app is not a replacement and must not be
called codedon.**

### 7.2 Gaps unacceptable for replacement, ranked by user impact

| rank | gap | user impact | status |
| --- | --- | --- | --- |
| 1 | **Git/SCM entirely absent** (routes, panel, hunk staging, diff, commit) | A coding agent edits files and the user has no in-app way to review, stage or commit them; the old product's review loop (`agents.md:328-356`, `gpui.md:3966-4065`) is gone | missing |
| 2 | **Terminal surface unreachable** (component built, never mounted; no terminal e2e; no restore/inbox/side-tabs/launcher/status; paste guard is `window.confirm`) | "Start a real shell/agent and watch it" — the old product's defining feature and the TUI-agent workflow — is unavailable in the app | missing (daemon capability present) |
| 3 | **Projects/clones/scrapbooks/repos absent** | The old product's core loop "library → project → built artifacts → check/test" cannot be performed; only read-only library browsing remains | missing |
| 4 | **File operations + bulk rename absent** (mkdir/delete/replace/rename_batch; no explorer context actions) | Users cannot create/delete/rename files in the app; the polished bulk-rename surface is gone | missing |
| 5 | **Content search/replace absent** (Search sidebar is filename-only; no UI for `/v1/search/content`; no replace-in-files) | Finding or changing code across a workspace is impossible in the app | partial |
| 6 | **LSP depth + diagnostics absent** (no hover/completion/definition/references/rename/code actions; Problems shows cargo only) | A Rust/TS IDE without language intelligence is a regression vs the old `ide-full` claim (`claims.md:90`) | partial |
| 7 | **Editor splits / tab menu / minimap / outline / breadcrumbs absent** | Multi-file comparison and tab management are materially worse than old `ide-split`/`ide-tab-menu` | missing |
| 8 | **Agent terminal workflow + ACP review/history/resume absent** | The old terminal launcher, tagged agent tabs, MCP wiring, per-hunk review, history/resume, adapter install have no replacement; the ACP panel alone is not the old agent story | **closed in B8.8** — presets + documented resume, MCP writer, review/hunks accept/revert, adapter install, history/resume and the receipt bridge landed (`docs/scaffold-b8.8-evidence.md`); remaining: no launch-time `--mcp-config` injection, install is not a durable job |
| 9 | **Packaging/updates not started (B7)** | No installer, no updater, no signed DMG — cannot ship to any user, and gate 4 cannot be run | missing |
| 10 | **Parity evidence not inspectable** (no committed captures, no parity matrix file, proxies not real webviews, stale PARITY/README) | The gate cannot be audited from artefacts; the documents understate the build (B4/B6) and overstate capture parity | process gap |

### 7.3 Intentional drops (not gaps)

Only the five decisions in `PARITY.md:123-134` are intentional: multi-tenant/quota layer, GPUI shell,
Python engine/worker, Orca PowerShell computer-use runtime, Cua Driver as base. Nothing else may be
called a drop; everything else above is a scheduled or unscheduled gap.

---

## 8. Proposed B8 work packages (with acceptance gates)

B8 closes the surface half of parity. B7 (packaging) is already a phase but has no evidence; it is a
release blocker and listed as B8.9 here so the gate is in one place. Each package is scoped to
**disjoint write areas** so parallel work does not collide: B8.1 `crates/engine/src/http/git.rs` +
`src/components/scm/`; B8.2 `crates/terminal` + `src/components/terminal/`; B8.3 engine files routes +
`src/components/explorer/`; B8.4 `SearchSidebar` + engine search; B8.5 `crates/lsp` + Problems/diagnostics;
B8.6 `src/components/editor/`; B8.7 `crates/library` orchestration + project UI; B8.8 agents +
terminal-launch; B8.9 packaging; B8.10 `tools/` + `docs/parity/`.

| package | scope | acceptance gates (must all pass) |
| --- | --- | --- |
| **B8.1 SCM/Git** — **LANDED (rev 15)** — | 10 `/v1/git/*` routes (status/diff/log/branches/hunks GET+POST/stage/unstage/commit/checkout) on `codedon-core` argv-only git; contract rev 14; SCM activity + changes/staged groups + diff editor + hunk decisions; keyboard S/U/D | contract goldens + route drift gate; real temp-repo engine tests (status/diff/stage/unstage/commit/checkout/hunk conflict, binary/oversize refusals, confinement); `e2e/scm.spec.ts` in Chromium+WebKit with aria snapshot, axe 0, keyboard staging, recorded commands; committed capture for `ide-scm`; `git status` clean after operations — **evidence `docs/scaffold-b8.1-evidence.md`** |
| **B8.2 Terminal in the app — LANDED** (`docs/scaffold-b8.2-evidence.md`: 11 engine routes, dock-mounted panel, 7 committed `ide-terminal-*` captures, 16/16 Playwright both browsers, real-daemon journey, survive proof rerun) | mount `TerminalPanel` in the shared dock + a Terminal activity/command; multi-tab + agent/app tags + status model; launcher (`+`/palette) over `/v1/agents/harnesses` + TUI catalogue; paste-guard modal (replace `window.confirm`); restore prompt + bounded raw-tail replay; inbox (declared status); side-tabs; engine `/v1/terminal` create/split/rename/focus/resize + transcript route | daemon 35-test gate + terminal crate 54 + new app tests; `e2e/terminal.spec.ts` in both browsers (create/type/resize/split/reattach/paste-guard/restore/inbox/launcher/side-tabs), axe 0, keyboard; rerun `terminald-survive` proof; committed captures for the 7 `ide-terminal-*`; reattach across a real app restart recorded |
| **B8.3 Files/explorer completeness — LANDED** | `codedon-core` mkdir/remove + `crates/engine/src/{file_ops,replace}.rs`; five `/v1/files` routes (mkdir/delete/replace/rename_batch/find, revision 16); Explorer context menu, new file/folder, rename, delete confirm, bulk-rename dialog (rustyfiles model port) | 10 real-binary route tests (confinement/secret/trust/caps/dry-run); Windows name rules + swap/cycle plan tests; `e2e/b8.explorer-search.spec.ts` both browsers (aria, axe 0, per-command bodies); captures `ide-explorer`, `ide-bulk-rename` — **evidence `docs/scaffold-b8.3-b8.6-evidence.md`** |
| **B8.4 Search and replace — LANDED** | Search activity over `/v1/search/{content,symbols,paths}` (modes/filters/caps) + `/v1/files/replace` dry-run then apply; hit-to-line navigation; measured view-model p95 | engine route tests for replace semantics/refusals; `e2e/b8.explorer-search.spec.ts` both browsers (query/filter/open-at-line/preview+apply, axe 0); capture `ide-search`; p95 1.67 ms against the 50 ms budget — evidence §6 |
| **B8.5 LSP depth + diagnostics — LANDED** | generic method table + codeAction, shell commands, CM6 hover/completion/lint, editor LSP bar (definition/references/format/code actions/rename preview+apply), Problems LSP+check merge with source/severity filters, Problems dock tab | fake-LSP Playwright journey in both browsers (hover/completion/definition/rename/code-action/diagnostics, axe 0); Problems rows+filters+navigation; capture `ide-panel-problems`; engine `codeAction` method unit test — evidence §4/§6 |
| **B8.5c LSP remaining — LANDED** | code lenses (`POST /v1/lsp/code_lenses` + `codeLens/resolve`, explanation of an unresolved/client command instead of a dead control), one allowlisted `POST /v1/lsp/execute_command` (fail-safe mutating classification, `confirm:"run"`, a `WorkspaceEdit` result returned as a preview plan), CM6 code-lens widgets + confirm dialog, CM6 signature help (trigger on `(`/`,`/typing, every overload, active parameter, Alt-ArrowUp/Down + Escape), pull diagnostics (`POST /v1/lsp/diagnostics`, `kind:unchanged`, push fallback when unsupported, merged with push in editor + Problems), and the per-workspace layer `<root>/.codedon/lsp.json` with restart-on-change and import scope | contract revision 23 (3 routes, 10 goldens, `lsp_confirmation_required`); fake-LSP matrix (codeLens resolve/commands, signature help, pull full/unchanged/unsupported, executeCommand edit); engine route tests (lens/execute/confirm/refusal/unsupported, pull merge fallback, workspace layer round-trip + restart + import); CM6 browser tests (lens buttons/read-only refusal, signature panel) Chromium+WebKit; Playwright keyboard/a11y journey both browsers, axe 0; captures `docs/evidence/gaps-lsp-remaining/ide-lsp-{code-lens,signature-help}.png` — evidence `docs/gaps-lsp-remaining.md` |
| **B8.5b LSP depth follow-ups — LANDED** | 7 new routes (workspace-symbols, inlay-hints, semantic-tokens, config GET/PUT/import/detect); `LspRequest.range` + codeLens generic verb; CM6 inlay-hint + semantic-token overlays, workspace symbol picker, selection code-action menu, Settings → Language servers (table/toggle/JSON/detect/import); persisted `<data>/lsp.json` | fake-LSP matrix in both encodings (4 overlay methods + range echo); engine route tests (overlays utf-16/utf-8, config disable→refusal→re-enable, import 3 shapes + detect); CM6 browser tests (overlay ranges, aria-hidden, zero-length drop) Chromium+WebKit; Playwright symbol picker keyboard + Settings flow + overlays, axe 0 both browsers; captures `ide-lsp-symbols`/`ide-lsp-settings` — **evidence `docs/gaps-lsp.md`** |
| **B8.6 Editor chrome — LANDED** | editor splits (right/down, per-pane tabs, versioned persistence), tab context menu (close family/save/pin/copy path/reveal/split), breadcrumbs, outline from documentSymbol, highlight token assertion; the minimap drop was retired in the gap phase (first-party canvas, `docs/gaps-minimap.md`) | split model + persistence Vitest cases; `e2e/b8.lsp-editor.spec.ts` both browsers (split, menu, breadcrumb navigate, outline, close-others, token colours, axe 0); captures `ide-split`, `ide-tab-menu`, `ide-highlights` — evidence §4/§5/§7 |
| **B8.7 Projects/clones/scrapbooks/repos + library workflow — LANDED** | 27 revision-17 routes (projects 11, clones/repos 6, scrapbooks 10) on a native orchestration runtime (`crates/engine/src/b8.rs`), durable build/clone/pull jobs, stored artifact SHA-256 + native licence bundle, Projects activity (rail/list/detail/actions), clone + scrapbook surfaces, RecordView "Use in project" enabled, MCP scaffold/vend/repo tools; contract revision 17 | 4/4 real-binary engine tests (build job → artifact SHA → licence bundle; trust/confirm/`..` refusals; real git clone/pull/checkout + one-job repo import; native catalogue/report/bundle/import); 6/6 Playwright in Chromium + WebKit (aria, axe 0, keyboard, confirmed commands); 10/10 Vitest; captures `ide-projects`, `ide-record` — **evidence `docs/scaffold-b8.7-evidence.md`**; the repo-scraper phase owner is closed by the gap phase reposcrap (`docs/gaps-reposcrap.md`); the `ide-home` starter cards remain open (stated §7/§8) |
| **B8.8 Agent terminal layer + ACP completion** — **LANDED** (`docs/scaffold-b8.8-evidence.md`: 12 revision-18 routes, 8-preset catalogue, MCP writer with merge/backup/refusals, review/hunks accept/revert, adapter install fake-npm matrix, history/resume across a real restart, receipt draft; Chat/Review/Changes panel + MCP trust dialog + AGENTS strip + preset launcher; 5 committed `docs/evidence/b8.8/*` captures; 6/6 Playwright both browsers; shell bindings 4/4) | terminal preset launch (harness → PTY argv), MCP config writer routes (`/v1/agents/config`, `/v1/agents/mcp`), review loop + per-hunk review routes/UI, ACP adapters/install, history/resume, receipt bridge, agent status/attention/notifications | fake ACP adapter matrix + fake npm install; `e2e/b8.8.agents.spec.ts` both browsers, axe 0; MCP wiring writes the documented files with backups/refusals; captures for `ide-agents` (Chat/Review/Changes) and `ide-terminal-agents`; history/resume survives an engine restart; remaining gaps in evidence §7 (no durable install job, no launch-time `--mcp-config`) |
| **B8.9 B7 packaging (already B7)** | NSIS per-user installer + optional MSI, notarized/signed universal DMG, signed updater channel + first-run permissions, help topics, `editor.formatOnSave` and `help.helpTopics` deferred settings | installer test matrix (install/upgrade/uninstall, per-user, signing); updater check/download/restart states; first-run permission flow; macOS app launch smoke on `macos-14`; Windows+macOS release artefacts with the full parity suite green (not `continue-on-error`); B6 §8 hand-off list closed |
| **B8.10 Parity evidence harness — LANDED 2026-12-03** | `docs/parity/` with one row per old capture (name, spec:test, committed screenshot + aria snapshot); `tools/parity.ps1` that fails if any of the 35 lacks an artefact; CI job on Windows+macOS; update `PARITY.md`/`README.md`; remove build-phase chips from product UI (`StatusBar.tsx`) and confirm the dead `TerminalPanel` code is gone (it was deleted by B8.2) | **Met as an artefact gate:** `tools/parity.ps1` exits 0 and names **35/35** surfaces (`docs/parity/REPORT.md`); CI runs it on windows-2025 + macos-14 and uploads the captures + manifest + report; `PARITY.md` current-state/gate table and `README.md` are current; the status-bar phase chip is removed; a repo-wide grep finds no `TerminalPanel` code reference. **`[NOT RUN]` and recorded with exact blockers** in `docs/parity/WEBVIEW-A11Y.md`: real-webview WDIO run (no tauri-driver/msedgedriver/WDIO here; a non-release-overlay shell build also exits on the updater plugin config) and the real screen-reader pass (no NVDA here; VoiceOver needs macOS) — both need the named runners, not a fake |

Sequencing: B8.1, B8.2, B8.3 and B8.4 are independent and can run in parallel. B8.5 depends on the
editor/e2e harness from B8.4 (shared fixture). B8.6 depends on the split model and can start after
B8.4. B8.7 depends on B8.3 (file operations) and B3 job APIs. B8.8 depends on B8.2 (terminal launch
path). B8.9 is independent but must be last for the release gate. B8.10 runs from day one (its matrix
is filled as packages land) and is the gate that finally closes PARITY.md §"The no-cut gate".

---

## 9. Immediate fixes (small, before B8 starts)

1. **Enable or reword RecordView "Use in project"** — the B5 scaffold/vend route now exists, but the
   button still says "phase B1b/B5" (`apps/codedon/src/components/library/RecordView.tsx:213-219`).
   Either wire it or change the reason to the dated remaining gap.
2. **Update `PARITY.md` and `README.md`** to the landed state (B4, B5, B6 complete; B7 absent; capture
   evidence is assertion-level, not artefact-level). The current text understates the build and
   misstates which captures are asserted.
3. **Reconcile MCP refusals** — `crates/mcp/src/server.rs:98-107` still refuses `fmt_*`, `repo_*`,
   `library_scaffold`, `library_vend` though B5 landed convert/scaffold/vend routes; each must either
   become a real tool or carry a dated decision.
4. **Remove the hardcoded phase chip** `B6` from the status bar (`StatusBar.tsx:92`) before any build
   is shown to a user.
5. ~~**Resolve the dead terminal component**~~ — **done in B8.2**: the component was replaced by
   the mounted `components/terminal/TerminalDock.tsx` and the dead `TerminalPanel.tsx` deleted.

---

## 10. Evidence appendix

### 10.1 Old-side evidence used for the matrix

- 35 captures: `scraplibrary/docs/img/ide-{agent-queue,agents,bulk-rename,debug,explorer,highlights,home,
  library,menu,palette,panel-output,panel-problems,panel-terminal,projects,quickopen,receipt-detail,
  receipt-fail,receipts,record,scm,search,settings-about,settings-search,settings,split,tab-menu,
  terminal-agents,terminal-inbox,terminal-launcher,terminal-live,terminal-paste-guard,
  terminal-restore-scrollback,terminal-restore,terminal-side-tabs,tools}.png` (35 files, inspected).
- 35-entry assertion matrix: `scraplibrary/tools/assert-ui.ps1:1431-1449`.
- Surface docs: `docs/gpui.md:179-965` (route parity), `:1833` (queue capture), `:2435-2860` (terminal),
  `:2969-3158` (terminal agents), `:3948-4065` (Git/splits), `:4769` (old debugger dock),
  `:668-803` (UI redesign contract), `:1133-1354` (layout/keymap).
- Capability docs: `docs/rust-engine.md:179-965`, `:1263`; `docs/terminald.md`; `docs/terminal-control.md`;
  `docs/agents.md`; `docs/claims.md:75-100`; `docs/installer.md`; `docs/distribution.md`.
- Old test/evidence scale cited by the old docs: 1,398 desktop Rust tests, 1,180 studio checks, 655
  engine tests (PARITY:62), 35 captures.

### 10.2 New-side evidence used for the matrix

- Contract/metrics: `contract/v1/VERSION` (revision 13), `contract/v1/golden/Routes.json` (157),
  `contract/commands.json` (46 command ids), `contract/v1/golden/LspRequest.json` (`method:"hover"`).
- Evidence records: `docs/PARITY.md`, `docs/DECISIONS.md`, `docs/scaffold-phase-b1-evidence.md` …
  `b6-evidence.md`, `docs/evidence/b1-library-captures.md`,
  `docs/research/phase-b7-packaging.md` (research only; no evidence file).
- UI surfaces: `apps/codedon/src/components/ActivityBar.tsx:18-30` (11 activities + settings/about),
  `AppShell.tsx:126-226` (main-area destinations and the Tasks/Tools/Output/Debug dock),
  `lib/model/shellReducer.ts:42-54` (Activity union — no `scm`, no `projects`, no terminal activity),
  `TerminalPanel.tsx` (self-referenced only; not imported by `AppShell`),
  `Sidebar.tsx` (tree, no context menu/file ops), `SearchSidebar.tsx` (filename quick open only),
  `RecordView.tsx:213-219` (disabled use-in-project), `AgentPanel.tsx:2-7,551-680` (queue present;
  no Review/Changes/history/resume/install).
- Tests: `e2e/*.spec.ts` — 54 test blocks across agent (4), b3 (4), b5 (6), b6 (9), debug (3),
  editor (6), library (9), receipts (5), shell (8); `playwright.config.ts:20-65` (2 projects,
  `screenshot: only-on-failure`).
- Engine HTTP modules: `crates/engine/src/http/` contains agents, b5, dap, documents, errors, events,
  files, index, jobs, library, lsp, mcp, middleware, receipts, recent, registry, routes, stages,
  terminal, workflows, workspaces — **no git, projects, repos, scrapbooks, search-replace**.
- Committed capture artefacts: `docs/evidence/step6/app-window.png` (1 PNG, verified by directory
  listing).

### 10.3 Reference: all new route templates (228 at the integrated revision 19; 157 at the original audit's revision 13)

`GET /v1/health`, `POST /v1/shutdown`; workspaces (6); files (5); documents (6); recent (1); events (2);
index (2); search (3); lsp (8); agents (23); receipts (18); mcp (3); terminal (5); library (20);
jobs (5); checks (3); workflows (7); stages (9); dap (16); tasks (2); tools (4); convert (2);
security (2); recipes (3). Full list: `contract/v1/golden/Routes.json`.

### 10.4 What this audit did not verify

- No launch of the new Tauri app or engine; no manual UX walk; no performance remeasurement.
- No launch of the old app; old behaviour is from its docs/captures/assertions.
- The untracked `crates/osverify/` and the modified `Cargo.toml`/`Cargo.lock`/`tools/check_dag.py` in
  the working tree were not evaluated (concurrent work).
- No judgement on visual design quality, only on surface/function parity.
