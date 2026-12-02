# Scaffold step 8 evidence — `codedon-index` + `codedon-lsp` (DAP deferred to 8b)

*Evidence record. Written 2026-12-02. Scope: scaffold step 8 of
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §14 — the engine-side code index and
the language-server client, their `/v1` surface (contract **schema revision 5**), the fake-server
protocol double, and the UI slice that consumes them. Requirements are §4.1 E2/E5/E6, §8.1/§8.2/§8.4,
§10 V1–V4/V8, §12, §14 step 8, and the research record
[`research/step-8-index-lsp-dap.md`](research/step-8-index-lsp-dap.md) (findings E75–E97).*

**DAP is not in this step.** Research E85 splits it to **step 8b** (§14 places DAP in Phase 2; the
index+LSP gate is already large, and the JSON-RPC framing layer this step owns is shared with DAP so
8b costs no re-architecture). **No `crates/dap` placeholder exists**: a crate that exposes nothing
would be fake functionality. The 8b hand-off is stated in §9 below.

---

## 1. The step in one page

| deliverable | state | where |
| --- | --- | --- |
| `codedon-index` (package `codedon-index`) | **complete** — pure query/schema/lang/symbol half + IO store/walker/parser/indexer | `crates/index/` |
| `codedon-lsp` (package `codedon-lsp`) | **complete** — first-party JSON-RPC framing, detection, pool, client, edit safety | `crates/lsp/` |
| `codedon-fake-lsp` protocol double | **complete** — real binary, real wire, misbehaviour matrix | `crates/lsp/src/bin/` |
| contract revision 5 | **blessed** — 13 routes, 34 types, 7 event types, 11 error codes, 117 goldens | `contract/v1/` |
| engine routes | **mounted and tested** against the real binary + the real fake server | `crates/engine/src/{services,http/{index,lsp}}.rs` |
| UI slice | **quick-open panel + view-models** (Vitest + Playwright Chromium/WebKit) | `apps/codedon/src/{lib/model/indexLsp.ts,components/SearchSidebar.tsx}` |
| DAP | **deferred to 8b** (no crate; design decided in research §5) | — |
| gates | index fake/golden suite, fake-LSP matrix, engine routes, DAG, deny, THIRD_PARTY, CI | §7 below |

**The nine research findings the implementation confirms or sharpens**

1. **Contentless FTS5 works and is what ships (E87).** `code.db` has three `content=''` tables with
   `contentless_delete=1`; delete/replace by rowid is exercised by the incremental suite. Two
   measured FTS5 DDL constraints were new (not in the research): the `=` in an fts5 option must not
   be spaced (`content = ''` → `vtable constructor failed`) and the argument list must stay on one
   logical line; and an FTS5 table may not have a column with the table's own name (so the table is
   `content(path, text)`, not `body(path, body)` as the research sketch had it).
2. **Query compilation once per language (E78)** is implemented as a process-wide query cache; the
   per-language goldens fail if a query no longer compiles.
3. **The grammar pack's own `tags.scm` are not shippable (E79)** — confirmed by test: the TypeScript
   fixture (`function`/`class`/`interface`/`enum`/`type`/arrow-function) is found only because the
   first-party query matches `function_declaration`/`class_declaration`/`method_definition`, which
   the grammar's published query does not.
4. **`unicode61` splits identifiers (E77)** — the `names` table keeps `_`/`$` with
   `tokenchars`, and the tokenizer test asserts `parse_document` ranks as the exact symbol.
5. **`async-lsp` cannot cancel (E81)** — the first-party layer owns ids; the fake matrix asserts
   `$/cancelRequest` is *sent* (fake stderr `cancel id=… method=…`) and that a timed-out request
   cancels.
6. **Tree-kill without `unsafe` (E83)**: `win32job` Job Object + kill-on-close on Windows,
   `process_group(0)` + `rustix::process::kill_process_group` on Unix; `kill_on_drop` alone would
   leave the server's grandchildren alive.
7. **Detection is per-OS (E89)**: PATH with `PATHEXT`, known directories (`%APPDATA%\npm`,
   `~/.cargo/bin`, `~/.scoop/shims`; `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`), 3 s
   probe, 60 s cache, and npm `.cmd` shims resolved by reading the shim → `node <cli.mjs>` instead
   of `cmd.exe /C`.
8. **A server is started only for a trusted workspace (E90)** — the engine route refuses with
   `workspace_not_trusted` (409) and the test proves no process is spawned for an untrusted folder.
9. **Revision 5 is additive and closed** — event/error vocabularies are closed, so this is a
   revision bump (E91); the step-7 revision-4 clients keep working (no route removed).

---

## 2. `codedon-index`

### 2.1 Crate shape and DAG

```
crates/index/
  src/query.rs     pure   QuerySpec → FTS5 MATCH, bm25 weights, caps, glob→LIKE, snippets/matches
  src/schema.rs    pure   DDL, pragmas, user_version, analyzer identity
  src/lang.rs      pure   language detection, 18-grammar-crate / 19-variant pack, 9-query pack
  src/symbol.rs    pure   SymbolKind/rows, capture→row mapping, Markdown/TOML/SQL fallback scanner
  src/parser.rs    IO     tree-sitter parse + the process-wide compiled-query cache + heuristic
  src/store.rs     IO     code.db: open/rebuild, batch writer, content/symbol/path statements
  src/walker.rs    IO     the **step-5** `walk_entries` + `IgnoreProfile::index` + index policy
  src/indexer.rs   IO     build job, incremental sync/rename/delete/rescan, two-phase search
  resources/queries/{rust,python,go,javascript,typescript,tsx,c,ccp,java}.scm
  examples/perf.rs       the recorded 20k-file measurement harness
```

DAG: `codedon-index → {codedon-model, codedon-core}` (the walker *is* the step-5 one, gate G8-2);
`codedond → codedon-index`; index never names `codedon-api` or the engine. `tools/check_dag.py`
enforces both directions (self-test has a step-8 accepted graph and three new rejection cases).

### 2.2 `code.db` schema (as built)

```sql
meta(key TEXT PRIMARY KEY, value TEXT)                 -- schema_version, analyzer_version,
                                                       --   root_key, files_total, built_at_ms, partial
files(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, lang TEXT NOT NULL, size INTEGER NOT NULL,
      digest BLOB NOT NULL, mtime_ms INTEGER NOT NULL, indexed_at_ms INTEGER NOT NULL) STRICT
symbols(id INTEGER PRIMARY KEY, file_id INTEGER REFERENCES files(id) ON DELETE CASCADE,
        name TEXT NOT NULL, kind TEXT NOT NULL, container TEXT, line INTEGER NOT NULL,
        byte_start INTEGER NOT NULL, byte_end INTEGER NOT NULL) STRICT
content USING fts5(path, text, content='', contentless_delete=1,
                   tokenize="unicode61 remove_diacritics 2", prefix='2 3', detail=full)
names   USING fts5(name, content='', contentless_delete=1,
                   tokenize="unicode61 remove_diacritics 2 tokenchars '_$'", prefix='2 3', detail=full)
paths   USING fts5(path, content='', contentless_delete=1, tokenize='trigram')
```

- `ANALYZER_VERSION = codedon-index/0.1.0;schema=1;tree-sitter=0.27.2;queries=8.1.0`. A mismatch in
  `user_version`, analyzer identity, **or** `root_key` (a moved workspace) deletes and recreates the
  file; a corrupt header is rebuilt. Never migrated (the research's "disposable by construction").
- Pragmas: WAL (verified by readback), `synchronous=NORMAL`, `foreign_keys=ON`, `temp_store=MEMORY`,
  `cache_size=-16000`, `mmap_size=0`, `wal_autocheckpoint=1000`, `journal_size_limit=16 MiB`,
  `trusted_schema=OFF`, `busy_timeout=5000`.
- Rowids: `files.id` is the rowid of `content`/`paths`; `symbols.id` is the rowid of `names`. That
  keeps replace/delete a single rowid operation and makes the joins explicit.
- **No content is stored.** Snippets are built by re-reading the visible page through core's fs
  boundary (bounded to 8 MiB per search), and a hit whose digest changed is reindexed inline before
  its snippet is built.

### 2.3 Ranking

| surface | statement shape | ranking |
| --- | --- | --- |
| content | `content MATCH ?1 ⋈ files`, filters bound (`langs` `IN`, `path_glob` → `LIKE … ESCAPE '\'`) | `bm25(content, 8.0, 1.0)`; `score = -bm25` |
| symbol | `names MATCH ?1 ⋈ symbols ⋈ files` | exact-name `+10`, definition-kind `+1`, `-bm25`; `ORDER BY rank DESC, name` |
| paths | `paths MATCH` (trigram, ≥3 chars) or `files.path LIKE` fallback | path order; **the UI ranks** (E88) |

Caps: content page ≤ 100 (default 50), symbol ≤ 100, candidates ≤ 200; `total_hits` is exact up to
10,000 and reported as the cap beyond; every response carries `truncated` + `duration_ms`.
Two-phase search is structural: `store::search_content` returns ranked ids only; `Indexer` adds
snippets. Cancellation: `Indexer::cancel()` sets the flag and calls rusqlite's `InterruptHandle`;
the engine's HTTP-drop path does the same.

### 2.4 Symbol extraction

- **9 first-party tag queries** (Rust, Python, Go, JavaScript, TypeScript, TSX, C, C++, Java).
  Each was derived from the grammar's published query, filtered to `@definition.*` only (references
  are LSP's job), and corrected: TypeScript/TSX match the real declaration nodes; Rust methods carry
  their `impl`/trait container; Java/C++ methods carry their class/field container where the grammar
  allows.
- **Grammar-only languages** (C#, Ruby, PHP, Bash, Elixir, JSON, YAML, HTML, CSS, XML) are parsed
  and extracted with a documented generic definition-node heuristic (node kinds ending
  `_declaration`/`_definition`/`_item`/`_specifier` + `name` field; JSON/YAML object keys are
  symbols).
- **Fallback scanner** for Markdown (headings), TOML (`[table]`), SQL (`CREATE TABLE/VIEW/FUNCTION
  …`), no grammar crate needed.
- A query that fails to compile is logged and cached as absent (the heuristic takes over), so a
  future pack mistake degrades instead of disabling the index; the per-language goldens catch it.
- Grammar ABI is asserted in a unit test for all 19 language variants (`13..=15`; Rust grammar is 15,
  TypeScript 14).

### 2.5 Incremental updates and the walker

- `walker::walk` calls **only** `codedon_core::ignore::walk_entries(root, IgnoreProfile::index(..))`;
  the G8-2 test is a source-level check that no `WalkBuilder`/second ignore dialect exists in the
  crate, plus `IgnoreProfile::index` is asserted to set `parents(true)` and a size cap.
- The index adds exactly two policies: secret-path exclusion
  (`codedon_core::secret::classify_path`) and its own caps (`2 MiB/file`, `500k files`, `2 GiB
  total`); a cap hit is `index_limit`, never silent truncation. Content-based secret classification
  and the binary/UTF-8 sniff happen at read time with `SecretPolicy::Refuse`, so a content-classified
  secret is absent from every row and every surface.
- Updates are digest-first: `sync_file(path, observed_digest)` is a **no-op when the digest matches**
  (no read, no parse); otherwise read→parse→one `write_batch` transaction. Rename moves the path and
  reindexes; delete removes rows; `rescan()` = full walk + a temp-table reconciliation that deletes
  rows the walk no longer sees (the "watcher gap hid a delete" case).
- Build is batched (256 files/transaction), cancellable after each committed batch, and records
  `partial=true` on cancellation so the next search says `degraded` honestly.

---

## 3. `codedon-lsp`

### 3.1 The first-party JSON-RPC layer

`src/jsonrpc.rs` implements `Content-Length` framing (`Content-Length` case-insensitive, extra
headers ignored, `\r\n\r\n`, exactly N bytes, UTF-8 JSON, **32 MiB frame cap checked from the header
before reading the body**, 16 KiB header cap), `Message`/`RequestId`/`ResponseError`, and a
byte-at-a-time reader test that proves a frame split across reads is handled. This is the one
framing implementation the future DAP client reuses (E81).

### 3.2 Detection

`src/registry.rs` ships **9 server descriptors** as data (rust-analyzer, typescript-language-server,
pyright, gopls, clangd, bash-language-server, yaml-language-server, json-language-server, csharp-ls)
with argv, version argv, root patterns and install hints, plus per-server overrides
(`path`, `args`, `env`, `initializationOptions` passthrough) and the pool/request deadlines
(5 s interactive, 30 s lifecycle, 10 s edit). `src/detect.rs`:

- explicit setting → PATH (`which`/`PATHEXT`) → known directories → npm `.cmd` shim read and
  resolved to `node <cli.mjs>`; unresolved shims are a typed `cmd_shim_unresolved` (never
  `cmd.exe /C`);
- `--version` probe with a real 3 s timeout and kill; result cached for 60 s (test asserts the
  second detection runs no probe);
- tests inject the environment (temp directories, `PATHEXT`) rather than mutating the process env.

### 3.3 Transport and process supervision

`src/transport.rs`: argv-only spawn, environment **scrubbed** to an allow-list (no engine token, no
`CODEDON_*`), `kill_on_drop(true)` plus Windows Job Object with kill-on-close or Unix process group
with `SIGKILL`; stderr captured into an 8 KiB tail; `CREATE_NO_WINDOW` on Windows.

### 3.4 Client, cancellation, encoding, diagnostics

`src/client.rs`:

- explicit ids: `send_request` returns `(RequestId, receiver)`, `cancel(id)` sends
  `$/cancelRequest` exactly once and removes the pending entry; `request(..)` times out and cancels
  with `lsp_timeout { method, elapsed_ms }`; late responses are counted as `stale_responses` and
  never matched to a new request (fake-recorded cancel asserted end-to-end).
- `initialize` advertises the architecture capability set (`utf-16` only; **no** semantic tokens,
  workspace symbols, folding range or document highlight) and negotiates the encoding: `utf-16`,
  `utf-8` (translated at the boundary with `codedon-document`'s `LineIndex`), anything else is a
  typed refusal.
- document sync: `didOpen`/`didChange` (full-document after the engine's coalescing)/
  `didSave`/`didClose`; the client keeps the text so encoding translation is exact.
- diagnostics: `publishDiagnostics` → `DiagnosticsEvent` (UTF-16 ranges, version, truncation at
  1,000); the engine converts it to the `lsp.diagnostics` event and publishes it on the SSE ring.
- server→client requests are answered here: `workspace/applyEdit` → `applied:false`,
  `window/showMessageRequest` → null (engine does not own UI), configuration/registration answered,
  unknown methods get `MethodNotFound` so a server cannot stall the read loop.

### 3.5 Edit safety (preview → apply)

`src/edit.rs`: `EditPlans::preview` converts a `WorkspaceEdit` (plain `changes` and
`documentChanges`, including annotated edits) from UTF-16 to byte offsets against the file's
**current** text, reads each target's SHA-256 through the boundary, refuses targets outside the root
/ VCS / `.codedon` / secret / binary / non-UTF-8 / overlapping edits, and returns a plan with
per-file `base_sha256`, a single-use `plan_<uuid>` id and a 60 s TTL. `apply` re-reads and compares
every digest **before writing a byte** — one mismatch aborts the whole sweep with `lsp_edit_stale` —
then writes atomically via the shared `WorkspaceFs` (same write lock as a document save) and rolls
back the files already written on failure. Resource operations (create/rename/delete) are **refused**
in step 8 (`resource_operation_unsupported`) because there is no rolled-back boundary primitive yet;
that is recorded as the 8b/9 hand-off.

### 3.6 Pool

`src/pool.rs`: one pool per workspace; key `(workspace, server)`; `ensure` detects/spawns/initializes
and caches; bound `5` servers (per root and total at this layer), LRU eviction at the cap, idle reap
after 10 min (`shutdown`/`exit` handshake then tree-kill), restart that invalidates the detection
cache, and a `ServerEntry` status list whose `not_installed` rows carry the registry's install hint.
A crash is reported (`failed` + stderr tail) and never restarted silently. An RSS guard is **not**
implemented (the research's sampling is platform work, step 12) — recorded as a limit.

---

## 4. Contract revision 5

13 routes, 34 types, 7 event types, 11 error codes, 117 goldens
(`cargo test -p codedon-api --test contract -- --ignored bless_contract` printed
`fnv1a128:4aef2db506d61a76975e1c5781799318`).

| area | additions |
| --- | --- |
| index | `GET /v1/index/status`, `POST /v1/index/rebuild` |
| search | `POST /v1/search/content`, `GET /v1/search/symbols`, `GET /v1/search/paths` |
| lsp | `GET /v1/lsp/servers`, `POST /v1/lsp/servers/{id}/restart`, `POST /v1/lsp/request`, `POST /v1/lsp/did_open|did_change|did_close`, `POST /v1/lsp/edit/preview|apply` |
| events (closed) | `index.progress`, `index.ready`, `index.rebuilt`, `index.limit`, `lsp.server_changed`, `lsp.diagnostics`, `lsp.progress` + `IndexEventPayload`/`LspEventPayload`/`LspWireDiagnostic` (UTF-16 ranges) |
| errors (closed) | `index_not_ready` 409, `index_limit` 409, `search_query_invalid` 422, `lsp_server_not_found` 404, `lsp_server_failed` 502, `lsp_timeout` 504, `lsp_cancelled` 409, `lsp_capability_missing` 422, `lsp_edit_stale` 409, `lsp_edit_target_refused` 403, `lsp_edit_plan_expired` 409 |

Deliberately absent from this revision: DAP routes/events/codes (8b), an edit-plan resource-operation
surface, and `POST /v1/lsp/cancel`. **Cancellation is instead observed from the HTTP request drop**:
axum cancels the handler future, a drop guard calls `LspClient::cancel(id)`, and the server receives
`$/cancelRequest` for the explicit id. That is the same mechanism with a stronger guarantee than a
shell-side "belt" route, and it cannot cancel the wrong request because ids are engine-owned.

---

## 5. Engine integration

- `crates/engine/src/services.rs`: `IndexService` (one `Indexer` per workspace, opened lazily, first
  build spawned in the background, `spawn_blocking` for SQLite/tree-sitter, progress → `index.*`
  events, `index_not_ready` while cold) and `LspService` (one `LspPool` per workspace, document-sync
  bookkeeping, trusted-workspace gate, `lsp.diagnostics` → event bus, edit plans, method→params
  mapping, capability check → `lsp_capability_missing`, server shutdown on engine stop).
- `crates/engine/src/http/{index,lsp}.rs`: the 13 handlers and the error mapping
  (`ServiceError` → the one envelope; core failures keep core's mapping).
- `AppState` gains `index` and `lsp`; the router mounts the routes inside the existing guard stack
  (token/contract/CSRF/body limits/deadline) — nothing bypasses the security stack.
- `Core::workspace_boundary(id)` exposes the **registered** `WorkspaceFs` (same write lock as saves)
  to the edit-apply path.
- Test hook: `CODEDON_TEST_LSP_SERVER` / `CODEDON_TEST_LSP_ARGS` point the registry at the fake
  binary for the integration gate (the same rule as `CODEDON_TEST_HOOKS`: never used by the product,
  named here).

---

## 6. UI slice

- `apps/codedon/src/lib/model/indexLsp.ts` (pure, Vitest): deterministic quick-open ranking
  (exact basename > prefix > substring > gappy subsequence, depth tiebreak — the TS ranking decision
  E88), diagnostics state with **version-stale marking and clearing**, `index.*` state parsing and
  honest labels ("Indexing 1,200/2,000…", "Index limit reached", "Index not built"), tree→candidate
  flattening, and the `RequestTracker` sequence guard (the view-model half of completion/search
  abort).
- `apps/codedon/src/components/SearchSidebar.tsx`: the Search activity is now enabled and renders a
  `SearchField` + ranked `ListBox` over the loaded tree; selecting a result opens the document
  through the same `controller.openFile` path the tree uses. The panel labels its scope honestly
  ("File-name quick open over the loaded tree. Content and symbol search use the engine index
  (`/v1/search/*`).").
- Tests: 13 new Vitest cases (`indexLsp.test.ts`, 102 Vitest total) and 2 new Playwright journeys on
  Chromium **and** WebKit (16/16 pass): quick-open by name → opens README in CodeMirror; the updated
  activity-bar aria snapshot (Search no longer `[disabled]`).

**UI limitation, stated plainly:** the workspace's generated bindings and the Tauri command
allowlist are step-6 artifacts; this step did **not** add engine-search shell commands (that would
need `ts-rs` projections, `command_metadata!` entries, binding regeneration and the bridge fixtures),
so content/symbol results are reachable through the HTTP contract and the view-models but not yet
wired into a sidebar panel. The diagnostics view-model consumes the real `lsp.diagnostics` event
shape; rendering gutter markers waits for the editor's LSP badge work in step 9 (it is the same
webview event path, no engine change). This is the honest boundary: the engine surface is complete
and tested; the shell command surface is the next UI step, not a silent half-implementation.

---

## 7. Gates and test evidence

**Rust gate suite (all run on this Windows host; the CI matrix adds macOS):**

| suite | result |
| --- | --- |
| `cargo test -p codedon-index --locked` | 52 unit + 9 gate tests pass (goldens, incremental matrix, tokenizers, secret/binary/limit, cancellation, disposable DB, walker identity) |
| `cargo test -p codedon-lsp --locked` | 29 unit + 11 fake-matrix tests pass (framing goldens, handshake/utf-8, hover/completion positions, diagnostics version+encoding, rename preview→apply with stale/outside-root, crash, server `applyEdit` refused, cancel recorded, timeout/cancel, oversize/garbage kill, detection+probe) + 1 ignored real-server report |
| `cargo test -p codedond --test index_lsp --locked` | 3 real-binary tests pass: index build→status→content/symbol/path search (`search_query_invalid` on empty), LSP detection→didOpen→hover UTF-16→`lsp.diagnostics` event→`ready` server entry, edit preview→stale refusal→apply→untrusted refusal |
| `cargo test --workspace --locked` | **green** (see §7.1 counts) |
| `cargo clippy --workspace --all-targets -- -D warnings` | green |
| `cargo fmt --all --check` | green after a line-ending repair (see deviation D3) |
| `cargo deny check` | green — `advisories ok, bans ok, licenses ok, sources ok` (new licences: tree-sitter/grammars MIT, `tree-sitter-elixir` Apache-2.0, `lsp-types` MIT, `which` MIT, `win32job` MIT OR Apache-2.0, `rustix` MIT arm, `streaming-iterator` MIT) |
| `python tools/check_dag.py --self-test` / `check_dag.py` | **20 self-test checks pass**; gate passes with 8 workspace crates and every edge downward (`index→{model,core}`, `lsp→{model,core,document}`, `engine→+index+lsp`) |
| `python tools/gen_third_party.py --write` | regenerated (+44 rows: 19 grammar crates, tree-sitter, lsp-types, which, win32job, rustix, and the transitive C build deps) |
| UI: `pnpm typecheck`, `pnpm lint`, `pnpm test` | green; 102 Vitest (13 new) |
| UI: `pnpm exec playwright test e2e/shell.spec.ts` | 16/16 (Chromium + WebKit), including the new search journey and the updated aria snapshot |

### 7.1 Measured index numbers (this host)

The harness is committed (`crates/index/examples/perf.rs`, deterministic xorshift64* generator,
seed `0x51ED2701`, same shape as the research corpus). Command:

```
cargo run --release -p codedon-index --example perf -- 20000 60
```

| measurement | value |
| --- | --- |
| fixture | 20,000 files, 58.5 MiB of source text (seed `0x51ED2701`), generated in 30.2 s |
| build (walk → read → secret/binary gate → parse → symbols → FTS5) | **38.3 s, 522 files/s** |
| `code.db` (measured after the writer closed, so the WAL is checkpointed) | **187.2 MiB, 3.20× of text** |
| content search, **rank only** (bm25 top-50, no re-read) | **p50 8.17 ms, p95 12.47 ms** over 20 queries |
| content search, **rank + snippets** (≤ 20 re-reads/search, 8 MiB budget) | **p50 22.15 ms, p95 25.73 ms** |
| symbol search (names FTS5, `-bm25` + boosts) | **p50 0.20 ms, p95 0.28 ms** |
| quick-open candidates (trigram) | **p50 0.07 ms, p95 0.16 ms** |
| incremental update (200 changed files, one digest-first `sync_file` + transaction each) | **10.0 ms/file** |

How these compare with the research harness (E75/E76/E95), stated plainly rather than rounded up:

- **The three search surfaces meet the step-8 gate thresholds at this corpus size** (content p95
  25.7 ms vs the 50 ms budget, symbol 0.28 vs 30, path 0.16 vs 10), but the content number is
  ~4.5× the research's 5.6 ms rank+snippet measurement because the product path does **more per
  visible file**: the confined fs boundary re-reads each snippet file and runs the content secret
  classifier, binary sniff, UTF-8 validation and SHA-256 digest (~0.7 ms/file), where the research
  harness read plain bytes. The engine builds snippets for the UI's first page (20 files) and
  reports the rest without snippets; rank-only (what a count/scroll-list request needs) is
  12.5 ms p95. Extrapolating rank+snippets to 100k files (posting lists ~5× longer, snippets still
  20 files) gives ~35-60 ms p95 — inside 50 ms only at the optimistic end, so **the 100k search
  gate remains a step-9/nightly item**, together with a snippet-read optimisation (a bounded
  64 KiB window read plus a cached secret verdict per digest) if the baseline is missed.
- **The build throughput is the real surprise and is recorded as a risk, not a win**: 522 files/s
  vs the research's 2.6-3.0k files/s parse+tools rate. The public `Indexer` path pays the same
  fs-boundary costs per file (secret classification + digest + metadata) that the research harness
  did not include, and writes one 256-file transaction per batch. A 100k-file build therefore
  extrapolates to ~190 s single-threaded, missing the research's 60 s budget; the indexer already
  batches parsing, so the follow-up is engine-side worker parallelism plus a cheaper read path
  (single read that returns classification+digest without a second scan), both scheduled for
  step 9 with the watcher wiring.
- **`code.db` is 3.20× of text, not the research's 0.62×.** The difference is corpus shape: the
  synthetic corpus is dense repeated identifiers (12M tokens over 58.5 MiB with a very small
  vocabulary), so FTS5's position lists and `prefix='2 3'` dominate; the research corpus was
  natural-language-ish with a far larger vocabulary. Size is still bounded and disposable; the
  recorded threshold (research gate: ≤ 150 MB at 100k, i.e. ~1.5× of 100k's ~105 MB) would be
  missed on this corpus shape too, and the nightly 100k job is where it gets a real baseline.
- **Incremental is 10 ms/file**, dominated by the durability commit per event (one transaction per
  watcher event) plus the same read path; the research's 0.027 ms/file was 200 updates inside one
  transaction. When the engine subscribes to the event bus (step 9) it can coalesce a burst into one
  batch, which is the fix; the primitive is already digest-first (a same-digest event does no read).


Advisory, not a stored baseline: this is one release build on this machine, and the product's
`codedon` release profile (fat LTO, `codegen-units=1`, stripped) is not the example's profile. The
step-8 gate thresholds from the research are **50 ms content p95, 30 ms symbol p95, 10 ms path p95**
(at 100k files, which this step did not generate); on the 20k corpus measured here every search is
well inside them, and the 100k gate item stays a recorded step-9/nightly item (see §9).

### 7.2 What the gate deliberately does not prove

- Any particular real server's behaviour: the opt-in `real_servers` test reports installed servers
  and hands-shakes them; the fake matrix is what proves the engine.
- macOS FSEvents freshness under the index, macOS process-group kill against a real server (the
  transport code is `cfg`-split and the CI matrix runs it, but this host is Windows).
- 100k-file build/search/memory: the measured corpus is 20k (research E95's 100k numbers were
  linear extrapolations; so are ours).
- The editor's rendering of diagnostics/quick-open results: the view-models and the search surface
  are tested, the gutter wiring is step 9.

---

## 8. Deviations and limits (every one intentional)

| # | deviation | reason |
| --- | --- | --- |
| D1 | **DAP absent** (no crate) | research E85; a placeholder crate with no functionality would be a lie. 8b hand-off in §9. |
| D2 | **18 grammar crates, 9 first-party queries** (research table had 20 grammars). `tree-sitter-scss 1.0.0` and `tree-sitter-less 1.0.0` are **not buildable with MSVC** (their build scripts pass `-Wno-unused-parameter` to `cl.exe`; measured failure on this host), so they are dropped; the remaining non-query grammars use the documented heuristic. | MSVC build failure is a hard blocker; a grammar bump/query addition is a recorded upgrade with a golden diff. |
| D3 | FTS5 table is `content(path, text)` not the research sketch's `body(path, body)`; DDL options are space-free and single-line. | measured FTS5 constraints: a column may not share the table's name, and a spaced/line-broken option list fails the vtable constructor. |
| D4 | Root `Cargo.toml` was accidentally re-serialised with CRLF by a shell edit and had to be normalised back to LF. | the step-3 release-profile gate parses the manifest with byte offsets and mis-read a CRLF file; the fix is the LF file plus this note. |
| D5 | `codedon-document` gained no new API; `codedon-core` gained only `Core::workspace_boundary`. | the edit-apply path needs the registered `WorkspaceFs` (same write lock as saves); no other core change. |
| D6 | `POST /v1/lsp/cancel` not shipped. | HTTP-request-drop cancellation is stronger and needs no exposed request id; recorded in the changelog. |
| D7 | Pool RSS guard not implemented. | platform memory sampling is `codedon-platform` (step 12); the sampling decision and the stat are recorded, not faked. |
| D8 | UI search uses the loaded tree, not the engine index. | requires new shell commands + `ts-rs` bindings + bridge fixtures (step-6 artifacts); the engine contract and view-models are ready. Diagnostics rendering likewise waits for step 9's editor badge. |
| D9 | `Indexer::status` reports `cold` on a first search; the **route** maps that to `index_not_ready` (409). | the engine owns the wire decision; the index stays a library with no API types. |
| D10 | Rename moves the path and reindexes; the contentless FTS row cannot be updated in place. | contentless table semantics; the engine reindexes immediately so a stale path never appears in search. |

---

## 9. Step-9 hand-off (and step 8b for DAP)

1. **8b — `codedon-dap`** (research §5): first-party session machine on this step's `jsonrpc` layer
   (stdio **and** loopback TCP; the engine binds the port), ~35 requests/events of first-party types,
   adapter detection via the same `detect` machinery (lldb-dap/debugpy/dlv stdio, codelldb TCP —
   exact CLI flag still unverified), `runInTerminal`/`startDebugging` typed refusals until terminal
   sessions exist, trust-gated `launch`, paged variables with the SSE 64 KiB frame cap.
2. **Editor badges**: consume `lsp.diagnostics` (view-model exists) and render gutter markers by
   document version, honouring `stale` and `truncated`; surface `index.*` progress in the status bar.
3. **Shell search commands**: `search_content`/`search_symbols`/`search_paths`/`index_status` as
   Tauri commands + `ts-rs` projections + bridge fixtures, then replace the tree-only quick open with
   the engine surfaces and add symbol/completion UI.
4. **Index watcher wiring**: subscribe the engine to the step-5 event bus for `file.*`/gaps and call
   `Indexer::sync_file`/`rename_file`/`remove_file`/`rescan` (the primitives are tested; the
   subscription is engine wiring, deliberately after the routes so the gate stays focused). This is
   the main functional gap of step 8 at the product level: the index is built on demand and updated
   by tests, not yet live from the watcher.
5. **Nightly performance job**: 100k-file fixture and stored p50/p95 baseline per research V8
   (build, content/symbol/path search, `code.db` size, RSS), 20 % regression fails; decide the
   runner size from the recorded duration.
6. **macOS real-server job**: the opt-in job covers both OSes in CI; verify position-encoding
   translation against a real rust-analyzer/tsserver and record the numbers.
7. **Deferred capabilities**: registration/dynamic capability handling beyond the fixed set,
   `workspace/symbol` deliberately absent (the index owns go-to-symbol), pull diagnostics
   (`textDocument/diagnostic`) only if a target server needs it, edit resource operations with a
   rolled-back boundary primitive, and completion prefetch/caching if the real-server opt-in numbers
   exceed the two-hop budget.
