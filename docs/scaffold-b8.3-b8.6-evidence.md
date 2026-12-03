# Scaffold B8.3–B8.6 evidence — files/explorer, search/replace, LSP depth + Problems, editor chrome

*Evidence record for parity phases **B8.3–B8.6** (`docs/PARITY-GAPS.md` §8). Governing documents:
[`PARITY-GAPS.md`](PARITY-GAPS.md) B8.3/B8.4/B8.5/B8.6, the old product's `docs/rustyfiles-adoption.md`
(the bulk-rename source), `docs/rust-engine.md` (files/search/LSP route parity), `docs/gpui.md` (editor
chrome and the seven captures) and the old `desktop/gpui/src/file_rename.rs` (the dialog model).
Commands were run on this machine (Windows 11, Rust 1.99.0, Node 26.13.0, pnpm 12.9.1, Chromium +
WebKit Playwright) on 2026-12-02 from head `48860f1` plus this phase's tree.*

**Claim status legend.** `[VERIFIED]` = a command below produced it. `[MEASURED]` = a number from this
machine with the command that produced it. `[BLOCKED]` = the gate is external to this phase in this
tree and the exact reason is named. Nothing is described as verified that was not run.

---

## 1. What landed

| phase | what landed |
| --- | --- |
| **B8.3** files/explorer + bulk rename | core `mkdir`/`remove` primitives (confined, symlink/VCS/root guards, atomic under the workspace write lock); five engine routes (`mkdir`, `delete`, `replace`, `rename_batch`, `find`); the `replace` route (phases B8.3/B8.4) with literal/regex, case, include glob, dry-run default, per-file caps, preview rows and `base_digest`-conditional apply; the swap-safe `rename_batch` executor over `codedon_core::rename::plan` (temp names, per-row statuses, rollback); the Explorer context menu, create-file/folder, rename, delete-confirmation and bulk-rename dialog (the rustyfiles dialog model ported to `lib/model/bulkRename.ts`) |
| **B8.4** search/replace | engine content/symbol/path search wired into the Search activity (modes, include glob, case, phrase/all/any, per-surface caps); `files_replace` preview → apply in the sidebar; hit navigation to `path:line:column`; the measured quick-open view-model p95 budget |
| **B8.5** LSP depth + diagnostics | the Tauri command layer for the engine's LSP surface (`lsp_servers`, `lsp_request` for the documented method table **plus `codeAction`**, `did_open/change/close`, `edit_preview/apply`); CodeMirror 6 integration (hover tooltips, server completion, `@codemirror/lint` diagnostics); the editor LSP bar (hover/definition/references/format/code actions/rename preview+apply/outline) with breadcrumbs; Problems merges LSP + `cargo check` rows with independent source/severity filters and per-row navigation; Problems is also a bottom-dock tab; a fake-LSP Playwright journey driven by a real typed `lsp.diagnostics` event frame |
| **B8.6** editor chrome | per-pane tab strips + horizontal/vertical split (model, reducer invariants, persisted versioned record); tab context menu (Close / Close others / Close to the right / Close all / Save / Pin / Copy path / Reveal / Split right / Split down) with right-click and Shift+F10; breadcrumbs; outline from `documentSymbol`; **minimap: documented no** (§7); a real syntax-highlight token assertion (keyword vs identifier computed colours) |

The old `ide-explorer`, `ide-bulk-rename`, `ide-search`, `ide-panel-problems`, `ide-split`,
`ide-tab-menu` and `ide-highlights` captures have committed replacements (§5).

## 2. Engine routes (contract revision 16)

Five additive `/v1/files` routes on `codedon-core`'s confined boundary. Every mutation needs workspace
trust; every path is a `RootRelativePath` (absolute paths and `..` are unrepresentable on the wire);
`replace` and `rename_batch` are **dry runs by default**.

| route | request → answer | guards / honesty |
| --- | --- | --- |
| `POST /v1/files/mkdir` | `FileMkdirRequest{path, parents}` → `FileMkdirResponse{entry}` | existing target `file_exists`; missing parent without `parents` `file_not_found`; root `invalid_request`; `.git`/`.codedon` `workspace_path_forbidden`; leaf symlink `symlink_refused`; publishes `file.created` |
| `POST /v1/files/delete` | `FileDeleteRequest{path, recursive}` → `FileDeleteResponse{path, kind}` | populated directory without `recursive` is the new `file_not_empty` (409, nothing partial); the workspace root is refused; a symlink leaf is refused (never followed); publishes `file.deleted` |
| `POST /v1/files/replace` | `FileReplaceRequest{path?, find, replace, case_sensitive, regex, include?, dry_run, max_files?, max_matches_per_file?}` → `FileReplaceResponse{files, skipped, total_matches, files_changed, dry_run, truncated}` | ignore-aware walk (VCS/build/hidden skipped, secrets skipped with reason), binary/non-UTF-8/too-large skips with reasons, 200 default/2,000 hard files, 1,000 matches/file, 20 preview rows; apply writes through the atomic `base_digest`-conditional write so a changed file is `file_conflict`; bad regex/glob `search_query_invalid`; literal replacement is literal, regex uses Rust `$1` |
| `POST /v1/files/rename_batch` | `FileRenameBatchRequest{dir, items[{from,to}], dry_run, confirm}` → `FileRenameBatchResponse{dir, rows, renamable, errors, dry_run, applied}` | Windows name rules (`codedon_core::rename::validate`); per-row `ok`/`unchanged`/`invalid`/`missing`/`duplicate`/`duplicate_target`/`collision`/`renamed`; a write requires `dry_run:false` **and** `confirm:true`; swap-safe temporary-name plan; a failed step rolls the applied moves back |
| `GET /v1/files/find` | `FileFindQuery{q, limit?}` → `FileFindResponse{hits, truncated}` | tree-profile walk (same ignore semantics as the listing), 50 default / 200 hard, path-ordered |

Contract: revision **16**, **466 golden cases**, **178 route templates**, **194 error codes** (added
`file_not_empty`), digest `fnv1a128:b3bd9069db8d68ff67a268acd115d810` `[VERIFIED,
cargo test -p codedon-api]`. The new types have TypeScript projections in `crates/api/src/bindings.rs`
and generated files in `apps/codedon/src/lib/api/generated/`.

**Engine gate.** `cargo test -p codedond --test files_ops` — 10 real-binary tests `[VERIFIED]`:
mkdir/delete confinement and kinds; untrusted mutations refused while `find` still reads; bounded
ignore-aware find; replace dry-run/apply/case/literal-`$`; regex semantics and query refusals; batch
preview rows and a swap apply (`a.md`↔`b.md` contents swap); invalid/missing/duplicate/unchanged rows;
every `/v1/files` contract route mounted; an omitted `dry_run` is a dry run.

**Write-lock and atomicity.** `mkdir`/`remove` take the same per-workspace `write_lock` as
`write`/`rename` in `codedon-core`, so Explorer mutations cannot interleave with a save or an LSP
edit apply. `replace` applies through `Core::write`, which is the atomic temp→sync→rename path.

## 3. Shell command layer

Fourteen new allowlisted commands (`files_rename`, `files_mkdir`, `files_delete`, `files_replace`,
`files_rename_batch`, `files_find`, `search_content`, `lsp_servers`, `lsp_request`,
`lsp_did_open/change/close`, `lsp_edit_preview/apply`), each a thin proxy to the engine; the shell
never resolves a path or re-implements a cap. The command registry, the capability file and
`tauri::command_metadata!` agree `[VERIFIED, cargo test --manifest-path src-tauri/Cargo.toml --test
bindings]`; the shell crate builds and its 121 lib tests pass `[VERIFIED]`.

**LSP method table (B8.5).** The engine's `POST /v1/lsp/request` accepts
`hover`, `completion`, `signature`, `definition`, `references`, `documentSymbol`, `formatting` and
(added here) `codeAction`; `request_params` builds the method's params and the engine translates every
position to UTF-16. Edit verbs are the existing `edit/preview` + `edit/apply` plan routes (rename,
format, code_action by index) with their stale/refusal safety reused unchanged. This is the
"documented generic-request method table" alternative the parity package allows, not a route explosion.

## 4. UI surfaces (phase requirement → where → assertion)

| surface | implementation | assertion |
| --- | --- | --- |
| Explorer context menu | `ContextMenu` (ARIA menu pattern) from the row's `⋯` button and right-click; actions per target kind (`lib/model/explorer.ts`) | Playwright: menu items + aria snapshot; axe 0 |
| create file/folder, rename, delete | React Aria `Modal`/`Dialog` forms; engine refusals shown verbatim; delete requires the directory acknowledgement | Playwright asserts the exact `files_mkdir`/`files_write`/`files_rename`/`files_delete` request bodies |
| bulk rename dialog | `components/Sidebar.tsx` `BulkRenameDialog` over `lib/model/bulkRename.ts` (find/replace, pattern `{n}`/`{n:03}`/`{name}`/`{ext}`/`{date}`, case, prefix/suffix; per-row current/new/status; counts; Apply gate) | Vitest 18 cases for the model (swap/cycle, duplicates, collisions, unchanged, counts); Playwright blocked → valid → apply with `dry_run:false, confirm:true` |
| Search modes/filters | `SearchSidebar` over `search_content`/`search_symbols`/`search_paths`, include glob, case, phrase/all/any, per-surface caps and the honest summary/truncation | Playwright asserts all three commands, the summary line, the p95 line and result-open at line |
| replace preview/apply | sidebar replace panel over `files_replace`, Preview required before Apply, skipped reasons listed | Playwright asserts the dry run first and then the apply call |
| LSP verbs in the editor | `components/editor/EditorLspBar.tsx` + `lib/lsp/model.ts`; hover/completion are CodeMirror extensions (`components/editor/lspExtensions.ts`) | Playwright: hover text, definition location + open, code-action list + plan, rename preview + apply by plan id, editor completion tooltip |
| diagnostics in the editor | `applyDiagnostics` maps the shell's applied `lsp.diagnostics` state to `@codemirror/lint` (`lintGutter` already in the T1 stack) | Playwright: the Problems journey proves the same state drives rows and navigation |
| Problems merge | `components/b3/ProblemsView.tsx`: LSP rows (`lspProblemRows`, stale batches excluded) + check rows (`checkProblemRows`), independent source/severity filters, counts, row navigation; also a dock tab | Playwright: 1 LSP + check rows, rust-analyzer status line, filters hide the right rows, row click reveals the editor, dock tab |
| tabs + menu | `components/editor/EditorWorkspace.tsx`: per-pane `Tabs` (one panel per tab so every `aria-controls` resolves), context menu, Shift+F10 keyboard path | Playwright: split into two panes/two tab strips, menu items, Close others leaves one tab, axe 0 |
| split | `lib/model/splits.ts` + reducer `split/*` + `normalizeSplit` (the two panes never activate the same tab); persisted `codedon:editor-split/v1` | Vitest 3 split cases (direction, activation, restore); Playwright split right |
| breadcrumbs / outline | breadcrumb buttons call `revealPath` / `openFile`; Outline calls `documentSymbol` and reveals a line | Playwright: breadcrumb visible, outline `main`/`greet`, click asks for the document symbols |
| syntax highlighting | CM6 static/lazy grammars + `codedonTheme` (unchanged); the assertion is new | Playwright computes the keyword and identifier token colours and asserts they differ |
| minimap | **dropped, documented** (§7) | — |

**Navigation contract.** A Problems/Home/Settings navigation sets the activity back to the editor
(`openFileAt`), while a Search hit keeps the Search sidebar; the Problems **dock** tab is unaffected
because it lives in the shared bottom dock. The LSP bar converts server `file://` locations to
workspace-relative paths before opening them (an outside-root location is shown, not opened).

## 5. Committed captures

`apps/codedon/e2e/b8.captures.spec.ts` drives the production bundle and writes into
`docs/evidence/b8.3-b8.6/`; Chromium is the committed set (the WebView2 proxy — the WebKit suite proves
the same surfaces with assertions):

- `ide-explorer.png` — the Explorer with the file-action context menu open.
- `ide-bulk-rename.png` — the bulk-rename dialog with counts, a blocked row and a disabled Apply.
- `ide-search.png` — content results and the replace preview.
- `ide-panel-problems.png` — Problems with LSP rows merged beside check diagnostics.
- `ide-split.png` — two editor panes, each with its own tab strip.
- `ide-tab-menu.png` — the tab context menu.
- `ide-highlights.png` — the highlighted editor with the outline open.

## 6. Tests and measured numbers

```text
[VERIFIED 2026-12-02 unless marked]

cargo test -p codedond --test files_ops                   10 passed
cargo test -p codedond --lib                              111 passed
cargo test -p codedon-core --lib                          111 passed, 1 ignored
cargo test -p codedon-api                                 73 unit + 8 contract (1 ignored bless) — revision 16,
                                                          466 goldens, digest fnv1a128:b3bd9069db8d68ff67a268acd115d810
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings --features custom-protocol
                                                          4 passed (registry = allowlist = capability)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --lib --features custom-protocol
                                                          121 passed
cargo clippy -p codedon-core -p codedon-api -p codedond --all-targets --locked -- -D warnings
                                                          PASS (0 warnings)
cargo fmt --all -- --check                                PASS
cargo test --workspace --locked -j 2                      PASS (every crate; a first attempt at the
                                                          default parallelism hit this host's page-file
                                                          limit — OS error 1455 — and was re-run) 
python tools/check_dag.py                                  DAG GATE PASSED: 18 crates
cargo-deny check                                           advisories ok, bans ok, licenses ok, sources ok
python tools/gen_third_party.py --check                    PASSED
pwsh tools/check-licence-gate.ps1                          PASS (rejects the AGPL fixture, exit 4)
pnpm typecheck                                             PASS (3 tsconfigs)
pnpm lint                                                  PASS
pnpm fmt:check                                             PASS
pnpm vitest run                                            356 passed (34 files)
pnpm third-party:web:check                                 PASS
pnpm licenses:check                                        PASS (79 shipped / 285 total)

pnpm exec playwright test e2e/b8.explorer-search.spec.ts e2e/b8.lsp-editor.spec.ts
                                                          34/34 both browsers — Chromium 17 + WebKit 17
pnpm exec playwright test e2e/b8.captures.spec.ts --project=chromium
                                                          7/7 captures written
```

**p95 budget (B8.4).** `[MEASURED]` the quick-open/search **view-model** (flatten 5,000 path
candidates + rank + cap) over 200 pages: **1.67 ms p95** (nearest rank), budget **< 50 ms**. The engine
route's own latency is the `codedon-index` suite's; the sidebar displays the running p95 of the
session's queries (`data-testid="search-p95"`).

Accessibility: every Playwright B8 test runs `@axe-core/playwright` with `wcag2a`/`wcag2aa` and asserts
**zero violations**; the tab strip is real RAC `Tabs` (one panel per tab), the menus are
`role="menu"`/`menuitem` with Escape/arrow handling, and every dialog is a labelled RAC `Dialog`.

## 7. Deliberate limits (named, not hidden)

- **Minimap: dropped, with a reason.** The old `ide-highlights` capture includes a minimap. CodeMirror 6
  has no core minimap and the maintained option is a canvas-render plugin that would add a dependency,
  a second render loop per pane and a new a11y surface. This build records the drop (PARITY-GAPS B8.6
  says "implement or documented no") instead of shipping a decorative canvas that does not match the
  editor's real line/selection model. The old capture's other functions (token colours, folding) are
  kept and asserted.
- **Search semantics.** The engine's content search is SQLite FTS5: term/phrase/all/any + include glob
  + case on the snippet. It does **not** offer regex content queries (FTS5 has no regex grammar); the
  *replace* route does and the UI says so. Context lines are the engine's bounded snippets.
- **LSP scope.** The generic request table covers the eight document-scoped verbs above.
  `workspaceSymbol`, `semanticTokens`, `inlayHints` and signature-help *UI* are not surfaced (the
  engine's routes/tables for them are future work); `codeAction` uses a cursor-collapsed range because
  `LspRequest` carries a position, not a range (the plan route's range arguments remain available).
  A server that does not advertise a capability answers `lsp_capability_missing`, shown verbatim.
  **Closed by the B8.5 follow-up:** `workspace_symbols`, `inlay_hints` and `semantic_tokens` routes +
  editor overlays, the config/import/detect routes + Settings surface, a selection-range `codeAction`
  and the `codeLens` generic verb are recorded in [`gaps-lsp.md`](gaps-lsp.md) (contract revision 19).
  Signature help, code-lens execution, semantic-token deltas/ranges, inlay-hint acceptance and
  pull diagnostics remain named follow-ups there.
- **Split persistence** is a versioned webview record (`codedon:editor-split/v1`, `globalThis.localStorage`)
  rather than `desktop.json` — the same stated choice B8.2 made for the terminal layout.
- **Tab menu keyboard path** is Shift+F10 (the platform context-menu chord); `Ctrl+W` already closes the
  active tab via the keymap. Tab rows cannot contain focusable buttons (axe `nested-interactive`), so
  the `⋯` affordance is a non-focusable presentation element and the menu is the accessible surface.
- **Problems navigation** from the activity switches the main area back to the editor (documented
  above); a dock-tab Problems click keeps the dock panel open.
- **No per-line/per-hunk review, no projects/library flows** — B8.7/B8.8 territory.
- **Real webview caveat.** Playwright Chromium/WebKit are the WebView2/WKWebView proxies (the B1–B8.2
  rule); a Tauri window run is B8.10's WDIO item.

## 8. File map (B8.3–B8.6)

- core: `crates/core/src/{boundary.rs,core.rs,error.rs}` (mkdir/remove, `file_not_empty`)
- api/contract: `crates/api/src/{files.rs,error.rs,routes.rs,lib.rs,bindings.rs,contract.rs}`,
  `crates/api/tests/support/fixtures.rs`, `contract/v1/{VERSION,CHANGELOG.md,schema.json}`,
  `contract/v1/golden/{File*,Routes,ErrorCodeVocabulary,ContractInfo,HealthResponse*}.json`
- engine: `crates/engine/src/{file_ops.rs,replace.rs,services.rs}`,
  `crates/engine/src/http/{files.rs,error.rs,mod.rs}`, `crates/engine/src/lib.rs`,
  `crates/engine/tests/files_ops.rs`
- shell: `apps/codedon/src-tauri/src/commands/{files.rs,index_lsp.rs,mod.rs,allowlist.rs}`,
  `src-tauri/src/engine/client.rs`, `src-tauri/capabilities/main.json`, `src-tauri/tests/bindings.rs`
- UI: `src/components/{Sidebar.tsx,SearchSidebar.tsx,ContextMenu.tsx,AppShell.tsx,Editor.tsx,b3/ProblemsView.tsx,shell.css}`,
  `src/components/editor/{EditorWorkspace.tsx,EditorLspBar.tsx,lspExtensions.ts}`,
  `src/lib/lsp/{model.ts,__tests__/model.test.ts}`,
  `src/lib/editor/extensions.ts`,
  `src/lib/model/{bulkRename,explorer,search,splits,tabs,dock,shellReducer,shellController}.ts`,
  `src/lib/model/__tests__/b8.test.ts`, generated `src/lib/api/generated/*` + `commands.ts` + tests
- e2e: `e2e/{b8Helpers.ts,b8.explorer-search.spec.ts,b8.lsp-editor.spec.ts,b8.captures.spec.ts,bridge.ts}`
- captures: `docs/evidence/b8.3-b8.6/*.png`; docs: this file, `docs/PARITY-GAPS.md`

## 9. Gate notes

- `cargo-deny check` and `python tools/gen_third_party.py --check` pass: the phase added **no new
  dependency** (`regex`/`globset` were already direct-adjacent in the graph and are declared in
  `crates/engine/Cargo.toml` only as workspace pins; `Cargo.lock` records the new edges on `codedond`).
- The contract revision is **16**; the previous phase's revision-15 types are unchanged (the golden
  diff is the five route types + `file_not_empty` + the projected search/LSP views).
- The Tauri shell (a separate cargo workspace) builds and its bindings/capability/allowlist gates pass
  on this host.
- `pnpm bindings:check` passes on the committed tree (the script's `git status` gate only passes once the
  generated files are committed, which is why it is listed after the commit rather than before it).
