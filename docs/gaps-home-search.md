# Home/Start, the global MRU tab switcher and search depth — phase B8.11 evidence

*Date: 2026-12-03. Scope: the `home` and `search` rows of `docs/PARITY-GAPS.md` (rows 1 and 6 of
Matrix A, the Home/Start + Search rows of Matrix B, and the "MRU tab switcher" note in the
settings/keymap row). This document records what was built, which engine commands/routes it really
calls, the tests and captures, the measured results, and the honest remainder. No commits, no
`git add`; the tree is left uncommitted for root integration.*

Contract revision for this work: **19** (combined with the B4b DAP and B8.5b LSP halves; the
revision-19 section of `contract/v1/CHANGELOG.md` documents all three). The search wire types in
this change: `ContentSearchRequest` gains optional `exclude_glob`, `regex`, `context_lines`;
`SearchSnippet` gains `context_before`/`context_after`; `PathSearchQuery` gains `exclude_glob`.
Goldens: 496 cases / 228 route templates; `cargo test -p codedon-api --test contract` — 8 passed,
1 ignored (the bless test) on the combined tree (`schema_digest=fnv1a128:cccc62f135c1f47a1009503d7d09f08e`).

---

## 1. Home/Start — the old `ide-home` partial is closed

The old capture's absent functions and the real route each one now uses:

| old `ide-home` function | implemented surface | real command / route |
| --- | --- | --- |
| RECEIPTS strip: create workspace receipt | **Create workspace receipt** button in the Home receipts strip; creates a claim of kind `workspace` for the active workspace | `receipt_create` → `POST /v1/receipts` |
| verified row | rows render the engine's `verdict`, `accepted`, `matches_stored` and signing state; the row's chip is `Verified` only for a `verified` verdict and `Failed (contradicted)` only for a contradicted one | `receipt_list` → `GET /v1/receipts` |
| verify | **Verify newest** re-derives the verdict and compares it with the stored seal; the notice states `state`, whether the stored verdict matched, and the signing state | `receipt_verify` → `POST /v1/receipts/{id}/verify` |
| "Start from the library" starter cards | cards are derived from **real** library responses: one card per category that actually returned an entry, with the engine's facet count and the visible pick ids | `library_status` → `GET /v1/library/status`; `library_search` → `GET /v1/library/search` |
| clone a repository | **Clone repository…** dialog (URL/path + optional row name); the engine runs `git clone` as a durable job, nothing is written into a workspace | `clone_create` → `POST /v1/clones` (`confirm: "call"`) |
| open the library | **Open the library** action | command `activity.library` |
| intent → project Start flow | card → dialog with three honest modes (see below) → job started → destination workspace opened | `library_scaffold` (`POST /v1/library/scaffold`), `library_vend` (`POST /v1/library/entries/{id}/vend`), sample: `dialog_pick_folder` → `workspace_create` (`POST /v1/workspaces`, `trust: true`) → `library_scaffold` → `workspace_open` |

The Start flow's modes:

1. **New project (scaffold)** — writes a project under a **trusted registered workspace** from the
   card's picks; then opens that workspace. If no trusted workspace exists the mode says so and
   points at the sample mode; no fake root is ever submitted.
2. **Vendor into a folder** — vendors the first pick plus its licence closure into the chosen
   trusted workspace (the dialog names the record id).
3. **Create sample workspace** — the user chooses a folder; it is registered **and trusted** with
   explicit prose, then the same picks are scaffolded into it and the workspace is opened. The
   engine's refusal (non-empty destination, untrusted root, invalid name) is shown verbatim.

Honest states (no fabricated data anywhere):

- library loading / not configured / engine error (with Retry) / ready-but-no-categorised-entries;
- receipts loading / no workspace / store error / empty ("No workspace receipts yet");
- receipts strip shows `stored verdict; acceptance withheld` and `stored verdict differs from the
  derived verdict` when that is what the engine answered;
- clone and Start failures render the engine's message; a successful Start opens the destination
  workspace (the Home notice is intentionally not asserted after that navigation).

## 2. Global MRU tab switcher

- **Model** (`apps/codedon/src/lib/model/mru.ts`): a use-ordered list (most recent first), a frozen
  switcher session (`order` + highlighted `index`), wrap-around stepping, a deduplicating/pruning
  invariant (closed tabs leave the list) and a versioned record codec.
- **State** (`shellReducer.ts`): `ShellState.mru`; `tabs/open`, `tabs/activate` touch the order,
  `tabs/close` prunes it and keeps an open switcher valid; `mru/restore` + `mru/switcher` actions.
- **Persistence** (`shellController.ts`): `codedon:tab-mru/v1` in the webview (the same choice
  B8.2/B8.6 made for terminal layout and editor splits, stated here); written on every order change
  and restored after the session restore, pruned to the restored tab ids.
- **Commands/bindings**: `tab.next` / `tab.previous` now cycle in MRU order (the first press freezes a
  session; later presses walk the frozen list, so repeated `Ctrl+Tab` never oscillates between two
  tabs). Two default bindings were added to the compiled keymap table (`Ctrl+Tab`,
  `Ctrl+Shift+Tab`); `contract/default-keymap.json` and `contract/commands.json` were regenerated
  through the existing artifact gate, and `b6DefaultKeymap.ts` through `tools/gen_b6_fakes.mjs`.
- **Visible switcher** (`components/TabSwitcher.tsx`): a non-modal dialog with a real listbox
  (`aria-selected`, `aria-activedescendant`, accessible name "Recently used tabs"), rendered from the
  frozen order; closes on Escape, Enter, a click outside, or 3 s idle; restores the previous focus.
  Arrow keys/Home/End move the highlight and activate that tab through the controller (the same path
  a click takes).

## 3. Search depth

### Wire / engine

- `ContentSearchRequest` (schema revision 19): `exclude_glob: Option<String>`,
  `regex: Option<bool>`, `context_lines: Option<u8>`; `PathSearchQuery`: `exclude_glob`;
  `SearchSnippet`: `context_before: Vec<String>`, `context_after: Vec<String>`.
- **Exclude glob**: translated with the existing `glob_to_like` and bound as
  `AND <path> NOT LIKE ? ESCAPE '\'` in the FTS content query, its count query and both path-search
  branches (trigram + short-query fallback). No SQL string is ever concatenated from user data.
- **Regex content query**: FTS5 has no regex syntax, so a regex query is a **bounded scan**, not a
  fake FTS expression: `codedon_index::Indexer::search_content_regex` walks the workspace with the
  existing step-5 walker profile (one walker, still G8-2), capped at 2,000 files / 1 MiB per file /
  32 MiB total, reads every candidate through the confined `WorkspaceFs` boundary with
  `SecretPolicy::Refuse`, matches with the `regex` crate, and builds snippets from the real byte
  offsets. It honours include/exclude/language filters, counts matches per file, reports `truncated`
  when the scan budget cut the answer, and works while the FTS index is cold (the honest alternative
  to `index_not_ready` for a query that does not need the index). An invalid pattern is the typed
  `422 search_query_invalid` refusal.
- **Context lines**: `context_lines` (0–5, clamped in `QuerySpec::normalized`) adds real surrounding
  file lines to each snippet as `context_before`/`context_after`; the match preview and its UTF-16
  `ranges` stay the matched line, so highlighting is not shifted by context.

### UI (`components/SearchSidebar.tsx`, `lib/model/search.ts`)

- Include glob (content), **Exclude glob** (content and files), **Regular expression** toggle
  (content), **Context lines** 0–5, and an explicit result count (`3 matches in 2 files`,
  `data-testid="search-result-count"`).
- A regex query never sends the FTS term mode (`all`/`any`/`phrase` are hidden and not submitted) and
  the summary says `bounded regex scan`; the panel states the fallback in prose.
- Context lines render as dimmed neighbours above/below the match line; the existing p95/summary,
  hit-to-line navigation and replace-preview flow are unchanged.
- Also fixed a real axe contrast defect found by the new keyboard test: the muted path text in a
  focused search row (2.82:1) now uses the primary text colour on the selection background.

---

## 4. Tests, captures and measured results

### Engine / index (real code, no mocks)

```text
cargo test -p codedon-index
  lib unit: 55 passed, 0 failed
  tests/gate.rs: 10 passed, 0 failed   (new: g8_10_exclude_context_and_the_bounded_regex_fallback)

cargo test -p codedond --test index_lsp the_search_routes_support_exclude_regex_and_context
  1 passed, 0 failed
```

The engine test drives the real `codedond` binary over the loopback HTTP routes and asserts:
exclude removes `web.ts` from an `export` search; `context_lines: 2` returns two real surrounding
lines (`}` first) with the preview still the matched line; the regex fallback finds
`fn\s+parse_\w+` in `src/lib.rs` with a match count; `(` is `422 search_query_invalid`;
`GET /v1/search/paths?q=lib&exclude_glob=src/**` removes `src/lib.rs`.

### Browser (production Vite bundle through the typed `window.__CODEDON_E2E__` bridge)

`apps/codedon/e2e/gaps.home-search.spec.ts` — 9 tests:

- Home: create + verify a workspace receipt (asserts the exact `receipt_create` claim and
  `receipt_verify` id; the strip's engine verdicts verified/partial/contradicted);
- Home: scaffold from a library category card (asserts the `library_scaffold` body: root, project,
  picks, `confirm:"call"`) and opens the workspace;
- Home: register a chosen folder + scaffold a sample (`workspace_create` with `trust:true`, then
  `library_scaffold`, then `workspace_open`);
- Home: clone (`clone_create` body with URL/name/`confirm:"call"`) and open-library action;
- MRU: `Ctrl+Tab` opens the switcher, rows are in use order, README.md is highlighted/activated,
  `Ctrl+Shift+Tab` walks back to main.rs, Escape closes, and `codedon:tab-mru/v1` holds the order;
- MRU: arrow keys move the list and Enter commits;
- Search: exclude + regex + context lines reach `search_content` with the exact fields, no FTS mode,
  the count and the context lines render, summary says `bounded regex scan`;
- Search: files mode sends `exclude_glob` to `search_paths`;
- Search: Enter submits, Space toggles the regex checkbox, the regex note is present.

Result on this host (isolated port/outDir to avoid the concurrent teammate's Playwright server):

```text
Final combined run (both projects, workers=1, retries=1, trace off): 18 passed (9 Chromium + 9 WebKit)
Chromium: 9 passed; WebKit: 9 passed.
Earlier WebKit run (workers=1, --retries=1) had 3 Playwright trace-file-close flakes
(`browserContext.close ENOENT`); each passed on retry and no assertion ever failed, which is why the
final run disables the trace (an artefact-cleanup race, not a product failure).
axe: 0 wcag2a/wcag2aa violations on every test's final state (the focused search-row contrast fix
     was required by the keyboard test)
```

Related existing suites (both browsers): `b6.spec.ts` + `shell.spec.ts` + `b8.explorer-search.spec.ts`
→ 46 passed, 2 flaky, **2 failures unrelated to this change** (`shell.spec.ts` "opens a file into the
CodeMirror editor" received `hename: Stringllo from the engine` — the concurrent B8.5b LSP
completion work is injecting text into the buffer; gap-lsp owns that file/feature and was told).

### Captures (committed under `docs/evidence/`)

| surface | artefact | written by |
| --- | --- | --- |
| `ide-home` (updated: receipts strip + starter cards + clone/open-library) | `docs/evidence/parity/ide-home.png`, `.aria.txt` | `e2e/parity.captures.spec.ts::ide-home` |
| **`ide-start`** (new) | `docs/evidence/b8.11/ide-start.png`, `.aria.txt` | `e2e/gaps.captures.spec.ts::ide-start` |
| `ide-start-dialog` (new; intent → project dialog) | `docs/evidence/b8.11/ide-start-dialog.png`, `.aria.txt` | `e2e/gaps.captures.spec.ts::ide-start-dialog` |
| `ide-tab-switcher` (new; MRU switcher list) | `docs/evidence/b8.11/ide-tab-switcher.png`, `.aria.txt` | `e2e/gaps.captures.spec.ts::ide-tab-switcher` |
| `ide-search` (updated: exclude/regex/context + count) | `docs/evidence/parity/ide-search.png` + `.aria.txt` **and** `docs/evidence/b8.3-b8.6/ide-search.png` | `e2e/parity.captures.spec.ts::ide-search`, `e2e/b8.captures.spec.ts::ide-search` |

The 35-surface parity mapping is intentionally **not** expanded: `ide-home` is the old name and is
updated in place; `ide-start`/`ide-tab-switcher` are new evidence for surfaces the old capture set
did not have. `tools/parity.ps1` should be re-run at integration so `docs/parity/manifest.json` and
`REPORT.md` record the refreshed `ide-home` capture hash.

### Vite / view-model

```text
node pnpm exec vitest run src/lib/model/__tests__/{b8,mru,home-start}.test.ts
  3 files, 34 tests passed
```

New/changed tests cover: the MRU order/step/prune/record codec and the reducer integration
(open/activate/close/restore/switcher); the receipt claim/row labels (Verified vs Failed
(contradicted), withheld acceptance, mismatch detail); starter-card derivation (only returned
categories, engine facet counts, visible picks, cap); scaffold/vend request bodies and the vendor
record id; Start-target validation; clone URL→name parsing and the completion refusal path; search
request bodies (regex omits the FTS mode, context clamp, exclude on content AND paths), context-row
flattening, the result-count line and the bounded-regex summary. The full suite also found the
new axe contrast issue fixed in `shell.css`.

### Full gate run on the combined tree (this host, 2026-12-03)

```text
cargo fmt --all --check                                  exit 0
cargo clippy --workspace --all-targets -- -D warnings    exit 0
cargo test --workspace --no-fail-fast                    all targets passed
cargo deny check                                         advisories ok, bans ok, licenses ok, sources ok
python tools/check_dag.py --cargo <cargo>                PASSED: 18 crates, every edge points down
python tools/gen_third_party.py --check                  PASSED (Cargo.lock + cargo tree unchanged)
tools/check-licence-gate.ps1                             PASS (AGPL-3.0-only fixture rejected)
pnpm licenses:check                                      passed (79 shipped / 285 total within allowlist)
pnpm third-party:web:check                               passed
pnpm lint                                                passed
pnpm typecheck                                           passed
prettier --check <changed UI files>                      passed
pnpm test (Vitest)                                       409/410 passed — the one failure is the
                                                         concurrent B8.5b `lsp_workspace_symbols`
                                                         command-client wrapper drift (gap-lsp's half)
```

Two shared revision literals had to follow the combined bless: `crates/engine/tests/core.rs`
(`18 → 19`, `ROUTES.len()` `217 → 228`, test renamed) and `crates/engine/tests/agents_workflow.rs`
(`18 → 19`); both tests now pass. `pnpm bindings:check` cannot pass on an uncommitted tree by design
(it fails on modified/untracked generated files); gap-lsp ran `pnpm bindings:export` for the
combined revision and the generated files are present. Full `pnpm lint` and `pnpm typecheck` were run
after deleting the temporary isolated Playwright build directory.

---

## 5. Files changed by this work (uncommitted)

Engine/contract:

- `crates/api/src/index.rs`, `crates/api/src/bindings.rs` (search projections),
  `crates/api/tests/support/fixtures.rs` (search fixtures) — combined revision-19 bless done by
  gap-lsp.
- `crates/index/Cargo.toml` (`regex`, `globset`), `crates/index/src/query.rs`,
  `crates/index/src/store.rs`, `crates/index/src/indexer.rs`, `crates/index/src/lib.rs`,
  `crates/index/tests/gate.rs`.
- `crates/engine/src/services.rs` (`content_search`, `path_search`).
- `crates/engine/tests/index_lsp.rs` (new route test); `crates/engine/tests/core.rs` and
  `crates/engine/tests/agents_workflow.rs` (shared revision literals `18 → 19`, route count
  `217 → 228` after the combined bless — needed so the workspace gate is green).
- `crates/config/src/keymap.rs` (default `Ctrl+Tab` / `Ctrl+Shift+Tab`), regenerated
  `contract/default-keymap.json`, `contract/commands.json`, `apps/codedon/src/test/b6DefaultKeymap.ts`.

App:

- `apps/codedon/src/lib/model/search.ts`, `home.ts`, `mru.ts` (new), `shellReducer.ts`,
  `shellController.ts`, `commandsRuntime.ts`.
- `apps/codedon/src/components/SearchSidebar.tsx`, `home/HomeView.tsx`, `TabSwitcher.tsx` (new),
  `AppShell.tsx`, `shell.css`.
- `apps/codedon/src/lib/model/__tests__/b8.test.ts` (search model additions),
  `__tests__/mru.test.ts` (new), `__tests__/home-start.test.ts` (new).
- `apps/codedon/e2e/gaps.home-search.spec.ts` (new), `gaps.captures.spec.ts` (new),
  `b8.captures.spec.ts` (ide-search), `parity.captures.spec.ts` (ide-home), `bridge.ts` fixtures
  (`search_content` context arrays, `workspace_create`/`dialog_pick_folder` for the sample flow).
- Captures listed in §4.
- `docs/PARITY-GAPS.md` rows 1/6 + Matrix B rows updated in this change; this evidence document.

## 6. Honest remaining items

- **Real-webview key delivery is not exercised**: like the rest of the B8 gate, the browser evidence
  is Chromium/WebKit proxies. In particular `Ctrl+Tab` must not be swallowed by a future real
  WebView2/WKWebView; `docs/parity/WEBVIEW-A11Y.md` already records the real-webview run as
  `[NOT RUN]` for the same reason. If a webview reserves the chord, the two default bindings are the
  single place to change.
- **MRU persistence is webview storage** (`codedon:tab-mru/v1`), not `desktop.json`; it restores only
  after the session restore has produced the tabs (a first run has nothing to order). This matches
  the split/terminal-layout precedent and is stated in §2.
- **Regex scan semantics are a bounded scan**, not the index: the 2,000-file / 32 MiB budget is
  reported as `truncated`; the regex crate runs per file (multi-line requires `(?m)` in the
  pattern); no FTS ranking applies (path order). The UI labels the mode and never calls it FTS.
- **Parity manifest/report regeneration** (`tools/parity.ps1`) is an integration step: the refreshed
  `ide-home` capture changes the host hash the manifest records; the mapping is unchanged (35).
- **Concurrent B8.5b LSP work** currently breaks `shell.spec.ts` (editor content) and the full Vitest
  suite's `lsp_workspace_symbols` command-client drift test; both belong to gap-lsp's half and are
  reported to them. They are not caused by this change.
