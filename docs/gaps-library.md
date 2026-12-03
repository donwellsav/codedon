# gaps-library — the B1b library/tools gaps: extras, repo scraper, `fmt_*` MCP tools, usage snippets

*Phase B1b, 2026-12-03. Contract revision **20** (`schema_revision=20`,
`schema_digest=fnv1a128:1efdb17c47650727096f2ea9b05bf67a`, **238 route templates, 502 golden
cases**). Input rows: `docs/PARITY-GAPS.md` §3 row 27 (`ide-tools`) / §4 library and MCP rows, and the
B1 no-cut ledger (`docs/scaffold-phase-b1-evidence.md` §9) / B8.7 §7.*

This phase closes the four library/tools gaps the parity audit named:

1. the old **library extras views** (wiki / CI workflows / corpora / tool catalogue / dependency
   ledger / app docs / languages);
2. the **repo-scraper** surface (the B8.7 evidence named it as having no owner phase);
3. the **`fmt_*` MCP tools** (the last family-level MCP refusal) and the remaining `repo_*` /
   `library_extras` tools;
4. the record's **usage snippets** (real call sites / recorded examples, with copy actions).

No release work, no new Python, and no invented entries: every row is a projection of a file the
configured library root actually carries, or the honest "unavailable" state.

---

## 1. Library extras indexes

**Data.** The old product generated seven indexes under its `catalog/` directory
(`tools/make_extras.py`): `wiki.json`, `workflows.json`, `corpora.json`, `tools.json`,
`dependencies.json`, `app-docs.json`, `languages.json`. B1 did not surface them; the library reader
did not even allow-list them (B1 §9: "not surfaced; data files are read for the matrix/context
only"). B1b add-list them as **optional named paths** (no tree walk, no digest change — they are
generated presentation, not the record data contract):

- `crates/library/src/extras.rs` — one typed projection per index, honest `available:false` + the
  missing file name when a root predates an index, a per-index licence caveat where the upstream
  repository has no licence file (craft-wiki, craft-common-actions), and case-insensitive substring
  search over the whole filtered set with paging (200 default / 500 max).
- `crates/library/src/root.rs` — the seven files join `ALLOWED_FILES` (21 entries, still explicit);
  `DIGEST_FILES` is unchanged at 12 by design (stated on the response).
- Routes: `GET /v1/library/extras`, `GET /v1/library/extras/{id}?q&offset&limit`.
- UI: the Library surface gained a **Catalogue / Extras / Repositories** navigation
  (`components/library/LibraryView.tsx`); `components/library/LibraryExtras.tsx` renders the index
  rail + table + search + pager. An unavailable index shows its missing file, never placeholder rows.

Real data read on this host (old checkout): wiki 286 pages, workflows 43, corpora 3, tools 309 across
17 toolsets, dependencies 181 rows (176 resolved), app-docs 18 sets (≈1.5k page rows), languages 53
locales. The synthetic test root carries small real-shaped copies and asserts the same shape.

## 2. Native repository scraper (no Python)

The old engine's repo scrapes were produced by a Python `reposcrap` worker; the rebuild ships no
Python (PARITY:131) and B8.7 recorded the repo-scraper as unowned. B1b adds the native replacement:

- `crates/engine/src/b8.rs` — `RepoIndexRecord` in the durable B8 store; a **bounded scan** reusing
  the scrapbook scanner (skip `.git`/`node_modules`/`target`/`dist`/`build`/…, skip secret-shaped
  names, 64 MiB hash cap, 20,000-entry cap, visited-file cap), per-file `path · kind · bytes ·
  sha256 · language` plus the SPDX licence detected from the index root's licence files, and a
  substring search over path/language/licence.
- Source rule: **either** an engine-owned clone (`<data>/b8/clones/<name>`, created by the existing
  B8.7 clone jobs) **or** one registered, trusted workspace directory with a confined relative path.
  Every write needs `confirm:"call"`; `..`, absolute paths and both-source requests are refused.
- Routes: `GET|POST /v1/repos/index`, `GET|DELETE /v1/repos/index/{id}`; new error code
  `RepoIndexNotFound` (`repo_index_not_found`, 404).
- UI: `components/library/RepoIndexPanel.tsx` — add form (workspace or owned clone), index list,
  catalogue table with size/SHA/language/licence, search, pager, delete; reachable even when no
  library root is configured (the scraper does not need the library).

## 3. MCP: the whole `fmt_*` family + the remaining tools

`crates/mcp/src/server.rs` now declares **45 tools** (was 37); the `fmt_*` refusal row is gone from
`UNDECLARED` (only the protocol-level refusals remain). *(The terminal-control follow-up of the same
day later took the surface to **52 tools** / `codedon-mcp/5` by declaring the seven remaining
`terminal_*` control verbs — see [`gaps-mcp-terminal.md`](gaps-mcp-terminal.md) and the current tool
table in [`mcp-server.md`](mcp-server.md).)* New tools and the engine route each calls:

| tool | engine route | sidecar tool |
| --- | --- | --- |
| `fmt_capabilities` | `GET /v1/convert/capabilities` | `fmt_capabilities` |
| `fmt_detect` | `POST /v1/convert/detect` | `fmt_detect` |
| `fmt_inspect` | `POST /v1/convert/inspect` | `fmt_inspect` |
| `fmt_extract_text` | `POST /v1/convert/extract` | `fmt_extract_text` |
| `fmt_convert` | `POST /v1/convert/file` | `fmt_convert` |
| `library_extras` | `GET /v1/library/extras[/{id}]` | — (library data) |
| `repo_index` | `POST /v1/repos/index` | — (native scan) |
| `repo_index_search` | `GET /v1/repos/index[/{id}]` | — (native catalogue) |

The server is still a thin `/v1` client: no sidecar or library logic moved into `codedon-mcp`. The
engine routes resolve a workspace-relative file (refusing `..`/absolute paths) and call the same
`FmtSidecar` the UI conversion uses; `ConvertToolResponse` carries both the parsed JSON (`result`)
and the raw text (`text`, bounded) so `fmt_extract_text`'s plain text is not lost.
`INSTRUCTIONS_VERSION` is `codedon-mcp/4` (a tool-surface change bumps it); the engine's status test
and the pinned digest count are updated to 45.

**Real round-trip:** `crates/engine/tests/mcp_tools.rs` spawns the real `codedon-mcp` binary against
a real `codedond` (library fixture + real `fmtmcp` sidecar), lists 45 tools, and calls
`fmt_capabilities`, `fmt_detect`, `library_extras` (list + wiki page) and `repo_index_search`. It
skips with the exact reason only when a binary is not built on the host.

## 4. Record usage snippets

`crates/library/src/snippets.rs` reads the two generated indexes the old record detail showed:
`catalog/usage.json` (real app call sites: `app`, `file`, `line`, `snippet`; ≤3 per record in the
old data) and `catalog/examples.json` (README/docs code blocks: `file`, `code`, `origin`). No
snippet is synthesised: a record with no entry in either file returns an empty block.

`LibraryRecordResponse` gained `snippets`, `snippet_total`, `snippets_truncated`; every snippet
carries its `kind` (`call-site`/`example`), where it was recorded and the bounded text (4,000
chars/item, ≤8 items). The Record view gained a fourth inspector tab, **Snippets**, with per-snippet
**Copy** buttons (through `clipboard_write_text`) and the honest count.

## 5. Tests and evidence

Rust:

- `crates/library/tests/extras_snippets.rs` — 7 tests: every extra surfaced with its rows, honest
  unavailable state, filtered paging over the whole set, typed unknown-extra error, real call
  site/example snippets, empty-not-invented for a record without snippets, typed id errors.
  `cargo test -p codedon-library --lib --tests` → 46 lib + 7 extras + 9 fixture_tree + 3 search_parity
  passed (`report_real` is the real-root test and is opt-in).
- `crates/engine/tests/repo_index.rs` — 2 tests: real scan of a registered workspace (size/SHA/MIT
  detection, secret/build skips, search, list, delete → `repo_index_not_found`), and the refusal
  matrix (confirm 409, both-sources/blank 400, missing clone 404, `..` `path_escapes_root`).
- `crates/engine/tests/fmt_tools.rs` — 2 tests against the **real `fmtmcp` binary**: detect/
  inspect/extract/convert file through the engine; confinement/missing-file/target refusals.
- `crates/engine/tests/mcp_tools.rs` — 1 test: real MCP stdio round trip (45 tools + 5 real calls).
- `crates/engine/tests/library.rs` — 9 tests now include the extras routes + record snippets.
- Contract: `cargo test -p codedon-api --test contract` → 8 passed + 1 ignored (bless); route table
  238.

Browser/Vitest:

- `e2e/gaps.library.spec.ts` — 6 tests, **6/6 in Chromium and 6/6 in WebKit**: extras list + honest
  unavailable + real search command + axe; keyboard Tab/Enter + `/`; repo list/search/delete with
  recorded commands; add-form validation + `confirm:"call"` create; repos reachable with no library
  root; record snippets rendered/copied + axe.
- Captures: new `docs/evidence/b8.12/{ide-library-extras,ide-library-repos,ide-record-snippets}`
  (PNG + aria), and the parity captures `ide-library`/`ide-record`/`ide-tools` are refreshed
  (`tools/parity.ps1 -SkipRun` → 35/35).
- `pnpm test` (Vitest) — the command-client drift test now covers the six new commands; the full
  suite is green in the integrated tree (the earlier `terminal_start_daemon` gap belongs to the
  concurrent terminal phase and is fixed there).
- `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check` green; `bindings:export` regenerated
  `generated/commands.json`, and `cargo test --manifest-path src-tauri/Cargo.toml --test bindings`
  → 4/4 (allowlist ↔ registry ↔ capability file).

## 6. Honest remainder

1. **The extras indexes are presentation, not evidence.** They are outside `catalog_digest`; an
   index edit is invisible to the drift gate (stated in the module and on the response). The records
   model remains the digested data contract.
2. **Repo index has no content full-text.** Search is substring over path/language/licence (the
   catalogue row fields); file contents are hashed but not indexed. No content search route is
   offered, so no "searched everything" claim is made.
3. **No scheduled re-index.** An index is a snapshot; the UI says so and `DELETE`/re-add is the
   refresh path. There is no file watcher on an indexed clone (B8.7 clones are not watched either).
4. **The old `reposcrap` four-phase pipeline is not reproduced** (scan/extract/policy/report). The
   replacement is one bounded scan + catalogue + search; the old scrape policy files are not parsed.
5. **`fmt_convert` uses the old convert filename rule** (`.docx`/`.md`/`.html`/`.htm`), so a `.xlsx`
   cannot be converted by path even though `fmt_inspect` can inspect it. The sidecar's wider pair
   table is exposed through `fmt_capabilities`; the route cap is the old B5 cap, unchanged.
6. **Real-webview execution and the screen-reader pass remain `[NOT RUN]`** with the rest of gate 4
   (`docs/parity/WEBVIEW-A11Y.md`); the browser runs are the WebView2/WKWebView proxies.
7. **Concurrent-tree note:** `crates/engine/src/http/agents_workflow.rs` and the terminal/agent UI
   are another owner's in-flight phase; this document does not evaluate them. The contract revision
   20 bless includes both phases' additive changes (their CHANGELOG section lists this phase's 10
   routes and types).
