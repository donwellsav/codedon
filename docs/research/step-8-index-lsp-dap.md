# Step 8 stack research — `codedon-index`, `codedon-lsp`, `codedon-dap`

*Research record. Written 2026-12-02. Scope: **scaffold step 8** — the engine-side code index
(`codedon-index`: walker integration, FTS5 schema, symbol extraction, ranking, incremental updates),
the LSP client (`codedon-lsp`: transport, client pool, registry/detection, config, diagnostics, edit
safety) and the DAP client (`codedon-dap`: framing, session machine, adapters) — plus the search API
surface, the protocol test doubles and the step-8 gate. Requirements are
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §4.1 E2/E5/E6, §8.2 (SQLite/FTS5),
§10 V1–V3/V8, §12 (licences), §14 step 8, and the step-7 record's hand-off
([`step-7-editor-stack.md`](step-7-editor-stack.md) §4.10, §8, §13).

**This document changes no application code.** It is a decision input: exact pins, the schema and
protocol shapes the three crates must have, rejected alternatives with reasons, measured numbers, the
step-8 gate in measurable form, risks with falsifiers, and proposed edits to the governing documents
(§11, proposed — **not applied**).

It continues the finding numbering: step 3 E1–E15, step 4 E16–E25, step 5 E26–E39, step 6/7 stack
E40–E56, step 7 E57–E74. **This record's findings are E75–E97.**

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata, a package's own declarations/source or a doc page, and the check is named;
`[MEASURED]` = a number produced on this machine, quoted with the command and the inputs;
`[PAIR]` = read from a first- or third-party source document, cited;
`[INFERENCE]` = engineering judgement from the evidence above, not observed;
`[PLANNED]` = decided but not yet true of any code;
`[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`; "the step-7
record" means [`step-7-editor-stack.md`](step-7-editor-stack.md); "the step-5 record" means
[`step-5-core-fs-stack.md`](step-5-core-fs-stack.md); "this §n.m" means this document. A version in
backticks with `=` is an exact pin.

**Where the repository actually is.** `crates/` holds `model`, `api`, `core`, `engine`, `storage`
(committed through scaffold step 6, `git log` head `c0ae8d2`). **Step 7 is landing in the working tree
while this research runs** (`crates/document` added to the workspace, contract revision 4 written,
`crates/api/src/documents.rs` present, 24 files modified uncommitted). So:

- the step-8 index/LSP/DAP crates do **not** exist yet; nothing here is constrained by their code;
- `codedon-document`'s position mapping (§4.1 E1.3) is a *dependency* of this step, not a
  re-decision — every LSP/DAP/search crossing goes through it;
- contract **revision 4 is taken** by step 7, so step 8's wire additions are **revision 5** (§6.3);
- step 7's G7-10 (`completion p95 through two hops with --fake-lsp`) **cannot pass without the
  stand-in LSP server this step builds** — the two steps' gates interlock (E97).

---

## 0. The stack in one page

Versions verified **2026-12-02** against the crates.io API and the package sources (§12) unless marked
*measured*.

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| index storage | **SQLite FTS5 in `rusqlite` (already pinned, `bundled`)** | `=0.43.0` (SQLite 3.54.1) | MIT (SQLite public domain) | step 4 already compiles FTS5/FTS3/JSON/RTREE/STAT4 from the amalgamation; measured 22k files/s insert and a 0.62×-of-text contentless index (§3.7) |
| index ranking | **`bm25()` with column weights**, top-50 per query | built into FTS5 | — | measured 0.65 ms @5k / 2.4 ms @20k files for a 20 %-DF term; no second scoring engine |
| symbol extraction | **`tree-sitter` + a pinned grammar pack + *first-party* tag queries** (grammar `queries/tags.scm` as the starting point, never shipped unmodified) | `=0.27.2` | MIT | parse + tags measured at 2.6–3.0k files/s single-thread, p95 parse ≤ 0.3 ms for Rust; the shipped queries are uneven (TypeScript: **0** definitions — E79) |
| grammars | 20 pinned `tree-sitter-<lang>` crates (§2.1) + a regex/heuristic fallback for the rest | per grammar | MIT (2 × Apache-2.0) | the pack covers **16 of the 26 Lezer Tier-1 languages** plus Bash/C#/Ruby/Elixir; Markdown/SQL/TOML/Liquid/WAST/Vue/Lezer have only stale or no crate and use the documented fallback (architecture E2) |
| index query layer | **pure Rust module** (`QuerySpec` → FTS5 `MATCH` string + boosts + caps), IO behind traits | — | — | §3.2 rule 5/V1: "`index` (query building)" is a pure crate half, and that is what makes the goldens deterministic |
| watcher | **step 5's one `notify` supervisor** + core's `IgnoreProfile::index` walker | already pinned (`notify` `=9.0.0`, `ignore` `=0.4.35`) | CC0-1.0 / Unlicense OR MIT | one walker, one watcher (step-8 gate says so explicitly); no second ignore dialect |
| JSON-RPC framing (LSP **and** DAP) | **first-party `codedon-lsp::jsonrpc` module** — `Content-Length` framing, explicit request ids, cancellation, per-request timeout, frame-size cap | ~450 lines + goldens | MIT OR Apache-2.0 | `async-lsp` cannot cancel an outbound request and pins `lsp-types` **0.95** (E81); DAP needs the same shape anyway |
| LSP payload types | **`lsp-types`** | `=0.97.0` | MIT | complete LSP 3.17 (`PositionEncodingKind`, `general.position_encodings` verified); 14.2M recent downloads |
| LSP server process control | `tokio::process` + **`win32job`** (Windows Job Object) / **`rustix::process::kill_process_group`** (Unix) | `=2.1.0` / `=1.1.6` | MIT OR Apache-2.0 / MIT arm | tree-kill **without a single `unsafe` block in our crates** and without creating `codedon-platform` early (E83) |
| LSP capability/registry | first-party: registry file + argv detection (`which` for PATH resolution) | `which =8.0.6` (MIT) | MIT | argv-only probes, 3 s timeout, 60 s cache; Windows PATHEXT and npm `.cmd` shims are the trap (E89) |
| DAP | **first-party client + first-party minimal DAP types** (shared framing with LSP) | — | MIT OR Apache-2.0 | every DAP crate is dead, types-only, or unproven (E84); the used surface is ~35 requests/events |
| DAP adapters | **detected, never bundled**: `lldb-dap`, `codelldb`, `debugpy`, `dlv` | LLVM 23.1.7 / v1.12.3 / 1.8.22 / v1.27.2 | Apache-2.0 WITH LLVM-exception / MIT / MIT / MIT | detected artifacts never enter `Cargo.lock`; a bundled LLDB is a large signed platform-specific artifact (§4.1 E6) |
| search UX | three surfaces: **quick open (paths, ranked in the TS view-model)**, **content search (FTS5/BTREE-ranked)**, **symbol search (own tokenizer)** | — | — | measured caps/cancellation shapes in §6; quick-open ranking is TS because `nucleo`/`nucleo-matcher` are **banned by `deny.toml`** (MPL-2.0) |
| protocol doubles | `--fake-lsp` / `--fake-dap` as **workspace binaries speaking the real wire**, plus a latency harness | new | our own | §10 V3; the fakes are the *only* way the LSP/DAP state machines and the 120 ms two-hop budget are testable in CI |

**The nine findings that change decisions rather than confirm them** (detail in the named section):

1. **FTS5's ranking is the slow part of a search, and `snippet()` is 2–4× the ranking cost**: at
   20,000 files the measured `bm25` top-50 is 2.4 ms but bm25+snippet is 5.6–5.8 ms, and FTS5 has no
   top-k pruning, so cost tracks the *posting-list length*, not the page size. Search must be
   **two-phase**: rank ids, then build snippets for the visible page only (§3.3, §3.7, E75/E76).
2. **Tantivy is 30–50× faster at ranked search and ~3× smaller than a stored-content FTS5 index — and
   still the wrong engine here**, because its per-file incremental commit is 1.7 ms/file against
   FTS5's 0.027 ms/file and it is a second storage engine whose crash semantics the product would have
   to own. It stays the documented fallback at ≥ ~1M files (§3.7, E75).
3. **`unicode61` splits identifiers at `_`** — `parse_1234` is two tokens. Preserving `_` with
   `tokenchars` multiplies the vocabulary **4.5–6×** (40,188 → 181,963 terms @20k files) and
   collapses loose phrase matches to exact ones (24 → 2 hits on the measured term). Symbol search
   therefore needs its own FTS5 table with its own tokenizer (§3.2, E77).
4. **The grammar crates' own `tags.scm` are not a symbol extractor you can ship.** Measured:
   `tree-sitter-typescript 0.23.2`'s tags query extracts **0 definitions from 600 ordinary TypeScript
   files**, while Rust/Python/Go/C++ yield ~15/file. `tree-sitter` also does not expose the query text
   as Rust data, so the pack is *ours*: MIT query files vendored per language, per-language tests, and
   a fallback (§3.4, E79).
5. **`async-lsp` 0.2.4 cannot cancel an outgoing request** — `ClientSocket::request()` assigns the id
   inside the main loop and never exposes it, and only *incoming* cancellation is implemented
   [VERIFIED source] — and it pins `lsp-types` **0.95**, not the 0.97 the architecture pairs it with.
   The LSP plumbing is therefore first-party (E81), which is also what lets LSP and DAP share **one**
   framing implementation.
6. **tree-sitter query compilation is 1.9–30.2 ms and dwarfs parsing** (C++: 30.2 ms compile vs
   0.22 ms parse/file). A naïve per-file `Query::new` measured **32 files/s** on C++; compiling once
   per language gives 2,578 files/s. This is a design constraint, not an optimisation (§3.4, E78).
7. **`tree-sitter` current is 0.27.2, not §4.2's `0.25.x`** — `TREE_SITTER_LANGUAGE_VERSION 15`,
   `MIN_COMPATIBLE_LANGUAGE_VERSION 13`, and every grammar crate depends only on
   `tree-sitter-language 0.1`, so the pack is ABI-compatible (measured: Rust grammar ABI 15,
   TypeScript ABI 14) (§2, E80).
8. **Process-tree kill needs no `unsafe` and no `codedon-platform` crate**: `tokio::process` +
   `win32job 2.1.0` (Job Object, kill-on-close, `assign_process(raw_handle)` — all safe) on Windows,
   and `Command::process_group(0)` + `rustix::process::kill_process_group` on Unix. `kill_on_drop`
   alone leaves grandchildren alive, which is exactly what a language server spawns (§4.3, E83).
9. **Every DAP crate is unusable for this product.** `dap` (dap-rs) is dead since 2024-02
   (`0.4.1-alpha1`, 2023); `emmy_dap_types 0.2.0` is a 3-star types-only fork pinned to DAP **1.62**;
   `dapts` is types-only; `dscode-dap 0.1.0` is one release old with 136 downloads. The first-party
   client stands (§5, E84) — and one measured transport fact matters: **the adapters do not share a
   transport** (lldb-dap and debugpy speak DAP over stdio; codelldb speaks it over TCP), so the client
   needs both.

**The three decisions a reader may disagree with, stated plainly:** (a) **no `async-lsp`** — the
~450-line framing layer is ours because cancellation is a product requirement and one framing layer
serves two protocols (E81); (b) **`codedon-index` stores no file content in the FTS5 table**
(contentless + `contentless_delete=1`; snippets are built from a bounded re-read of the visible page),
which is the difference between a ~105 MB and a ~345 MB index at 100k files (E87); (c) **DAP is
researched here but split into step 8b** — architecture §14 puts DAP in Phase 2 while §3.1/§3.3 list
the crate now, and shipping the checkpointed debugger client in the same step as the index would make
step 8 unmeasurable (E85). Each has a named falsifier (§9).

---

## 1. Method

1. Read the requirements and boundaries first: §4.1 E2 (tree-sitter only for the index), §4.1 E5 (LSP
   clients live in the engine; pool bounds; edit-safety rules), §4.1 E6 (DAP first-party), §8.2
   (SQLite/FTS5 verified at step 4), §8.4 (secret exclusion from index/search), §10 V1/V2/V3/V8
   (pure-crate testing, contract goldens, fake adapters, performance budgets), §12/§12.1/§12.3
   (licence gate), §14 step 8 (its gate is the baseline this document makes measurable); the step-7
   record §4.10 (the LSP seam, `lsp_cancel`, `--fake-lsp`, UTF-16 boundary) and §13 item 6 (real
   server position-encoding behaviour is step 8's to discharge).
2. Read the repository, not a summary: `Cargo.toml` (workspace pins, the step-7 additions landing in
   the working tree), `deny.toml` (allow-list and the **`nucleo`/`nucleo-matcher` bans**),
   `crates/core/src/ignore.rs` (`IgnoreProfile::{tree,index}`, `walk_entries`, `index_walker`,
   `FILTERED_DIRS`), `crates/core/src/{watch.rs,event.rs}` (the one watcher supervisor, ring, gap
   reasons), `crates/model/src/event.rs` (`FileEventPayload`, the closed `EventType`),
   `crates/api/src/{routes,error}.rs` (route table, the closed error vocabulary),
   `contract/v1/{VERSION,CHANGELOG.md,golden/Routes.json}` (revision 3 committed; revision 4 written
   by step 7), `crates/engine/tests/support/mod.rs` (`CARGO_BIN_EXE_codedond` — the harness pattern
   the fakes must fit), `tools/check_dag.py` (the crate-graph gate whose table step 8 extends).
3. Queried live registries on 2026-12-02: crates.io `/api/v1/crates/<name>` (max stable, SPDX,
   publish date, MSRV, edition, features, downloads), npm registry (`typescript-language-server`,
   `pyright`, `vscode-langservers-extracted`, `yaml-language-server`, `bash-language-server`,
   `vscode-json-languageserver`), PyPI (`debugpy`, `pyright`), Go module proxy (`gopls`), GitHub
   releases/commits (`rust-analyzer`, `go-delve/delve`, `vadimcn/codelldb`, `llvm/llvm-project`,
   `sztomi/dap-rs`, `EmmyLuaLs/emmy_dap_types`, `oxalica/async-lsp`, `gluon-lang/lsp-types`,
   `ribru17/gen-lsp-types`).
4. **Read the source of every candidate crate**, not its summary: `async-lsp 0.2.4` (`lib.rs` request
   path, `concurrency.rs`, `omni_trait_generated.rs`), `lsp-types` 0.95/0.97 (`uri.rs`,
   `PositionEncodingKind`, `general` capabilities, `Request`/`Notification`/`Cancel`),
   `lsp-server 0.10.0` (`Connection`, `Message`, `ReqQueue`), `tree-sitter 0.27.2` (`api.h` ABI
   constants, `binding_rust/lib.rs` `Query`/`QueryCursor`/`StreamingIterator`), the grammar crates
   (`Cargo.toml`, `bindings/rust/lib.rs`, `src/parser.c` `LANGUAGE_VERSION`, `queries/tags.scm`
   **full text read**), `emmy_dap_types 0.2.0` (`requests.rs` command enum, `base_message.rs`,
   `utils::get_spec_version`), `dapts`, `dscode-dap`, `gen-lsp-types 0.11` (`json_rpc.rs`),
   `win32job 2.1.0` (`job.rs`/`limits.rs`/`query.rs`), `which 8.0.6` (`finder.rs`, PATHEXT), `rustix`
   `process::kill_process_group`, `tantivy 0.27.0` (`collector/top_score_collector.rs` — `TopDocs`
   is no longer a `Collector`; `.order_by_score()` is required), `tokio 1.54.1`
   (`process::Command::{process_group, creation_flags, kill_on_drop}`).
5. **Measured on this machine what the design depends on** — FTS5 index shapes and query cost,
   Tantivy on the same corpus, tree-sitter parse + tag-query cost per language, and binary/grammar
   sizes. Host and exact commands in §3.7/§12. The harness is scratch code under the session temp
   directory, **not part of the repository**; its generator is deterministic (xorshift64* seed
   `0x51ED2701`) so every number is reproducible from the recorded parameters.
6. **No number in this record is presented as a measurement of a language server, a debug adapter or
   a 100k-file repository.** The largest corpus measured is 20,000 synthetic files; 100k figures are
   *linear extrapolations from measured throughputs*, labelled as such, and they are specifications
   for step 8's gate, not evidence about a real workspace.
7. Every important claim is stated so a later step can fail it. Where this pass could not verify
   something (macOS behaviour, real servers' capability negotiation, codelldb's exact transport flag,
   memory ceilings), it is `[UNVERIFIED]` and names the step that must discharge it.

**What this pass does not do.** It does not create any crate, does not build an index over a real
repository, does not run rust-analyzer / tsserver / pyright / gopls / lldb-dap / debugpy, does not
run anything on macOS, does not measure memory (RSS) of an index build, and does not implement the
contract revision it proposes. The step-7 work in the working tree is treated as a dependency, not
reviewed.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

**Rust — all versions are the current max stable on crates.io on 2026-12-02; every one satisfies
the workspace's declared MSRV 1.98** (`rust-version = "1.98"`).

| crate | pin | licence | MSRV | role / note |
| --- | --- | --- | --- | --- |
| `rusqlite` | `=0.43.0` (already pinned, `bundled`+`backup`) | MIT (SQLite public domain) | — | the index is **a second SQLite database file** (`<workspace>/index/code.db`, §8.1); FTS5/JSON/RTREE compile from the amalgamation (step-4 evidence). **No new dependency.** |
| `tree-sitter` | `=0.27.2` | MIT | 1.90 | parses the index corpus only (never the editor). Features: default `std` only — **`wasm` is never enabled** (`wasmtime-c-api-impl` is a second runtime and hundreds of crates) |
| `tree-sitter-language` | `=0.1.9` | MIT | — | comes through the grammar crates; pinned because the ABI carrier is recorded |
| `tree-sitter-rust` | `=0.24.2` | MIT | — | `LANGUAGE`; grammar ABI **15** [MEASURED `src/parser.c`] |
| `tree-sitter-typescript` | `=0.23.2` | MIT | — | `LANGUAGE_TYPESCRIPT`, `LANGUAGE_TSX`; grammar ABI **14** [MEASURED]; **its `tags.scm` is not usable as-is (E79)** |
| `tree-sitter-javascript` | `=0.25.0` | MIT | — | complete `tags.scm` (reference for what ours must look like) |
| `tree-sitter-python` | `=0.25.0` | MIT | — | |
| `tree-sitter-go` | `=0.25.0` | MIT | — | |
| `tree-sitter-c` | `=0.24.2` | MIT | — | |
| `tree-sitter-cpp` | `=0.23.4` | MIT | — | biggest grammar state tables (3.8 MB rlib) |
| `tree-sitter-java` | `=0.23.5` | MIT | — | |
| `tree-sitter-json` | `=0.24.8` | MIT | — | |
| `tree-sitter-html` | `=0.23.2` | MIT | — | |
| `tree-sitter-css` | `=0.25.0` | MIT | — | |
| `tree-sitter-php` | `=0.25.2` | MIT | — | |
| `tree-sitter-yaml` | `=0.7.2` | MIT | — | |
| `tree-sitter-bash` | `=0.25.1` | MIT | — | |
| `tree-sitter-c-sharp` | `=0.24.0` | MIT | — | |
| `tree-sitter-ruby` | `=0.23.1` | MIT | — | |
| `tree-sitter-scss` | `=1.0.0` | MIT | — | Sass/SCSS tier |
| `tree-sitter-less` | `=1.0.0` | MIT | — | |
| `tree-sitter-xml` | `=0.7.0` | MIT | — | |
| `tree-sitter-elixir` | `=0.3.5` | **Apache-2.0** (not dual) | — | allow-listed; recorded because §4.2 assumed every grammar is MIT |
| `lsp-types` | `=0.97.0` | MIT | — | LSP 3.17 payloads; `PositionEncodingKind` + `GeneralClientCapabilities.position_encodings` verified; `Uri` is `fluent_uri` (conversion owned by `codedon-lsp`, E82) |
| `which` | `=8.0.6` | MIT | 1.70 | PATH/PATHEXT resolution for server detection (Windows `.EXE/.CMD/.BAT`, `which_all` for duplicates) |
| `win32job` | `=2.1.0` (target `cfg(windows)`) | MIT OR Apache-2.0 | — | Job Objects: `Job::create`, `limit_kill_on_job_close`, `assign_process(isize)`, `query_process_id_list` |
| `rustix` | `=1.1.6` (target `cfg(unix)`) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 1.65 | **the MIT arm satisfies `deny.toml`**; `process::kill_process_group(Pid, Signal)` — safe, no `unsafe` in our crate |
| `tokio` | `=1.54.1` (already pinned) | MIT | — | **feature change**: add `process` and `io-util` (pipes: `ChildStdout`, `AsyncBufReadExt`). No `io-std`, no `net` change |
| `tracing` / `serde` / `serde_json` / `uuid` / `sha2` / `hex` / `atomic-write-file` / `thiserror` / `memchr` / `tempfile` | already pinned | — | — | reused: tracing spans per server, plan ids (`uuid` v4), `base_sha256` (`sha2`+`hex`), atomic multi-file apply (`atomic-write-file`), test dirs |
| `ignore` | `=0.4.35` (already pinned) | Unlicense OR MIT | — | the walker; **used through `codedon-core`, never configured again** (gate G8-2) |

**Grammar-pack rule.** Each grammar is pinned exactly and recorded in `THIRD_PARTY.md` like any other
dependency; **a grammar bump is a recorded upgrade with a symbol-extraction golden diff**, the same
policy step 7 applies to Lezer grammars (its §5.3). Grammars whose `parser.c` reports an ABI below
`TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION` (13) are rejected by a build-time assertion, not a
runtime surprise [VERIFIED `api.h`: `TREE_SITTER_LANGUAGE_VERSION 15`,
`TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION 13`].

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version on 2026-12-02 | licence | status | why |
| --- | --- | --- | --- | --- |
| **Tantivy** | `0.27.0` (2026-10-17) | MIT | **rejected now; documented fallback** | measured: 30–50× faster ranked search (0.05 ms vs 2.4 ms top-50 @20k files), 3× smaller than stored-content FTS5 (21 MB vs 69 MB) — **but** 1.68 ms/file incremental commit vs FTS5's 0.027 ms/file, a second storage engine with its own crash/recovery story, and a ~60-crate dependency subtree. Trigger to revisit: search p95 above budget on a ≥1M-file workspace (E75) |
| **custom B-tree + hand-rolled tokenizer** | — | — | rejected | re-implements Unicode tokenisation, ranking and phrase matching (the three things FTS5 is good at) to save nothing: FTS5 is already compiled into the pinned SQLite |
| **`async-lsp`** | `0.2.4` (2026-04-24) | MIT OR Apache-2.0 | **rejected** | cannot cancel an outbound request (the id is assigned inside the main loop and never exposed; only *incoming* cancellation exists — verified `lib.rs`/`concurrency.rs`); pins `lsp-types ^0.95` (verified `Cargo.toml`), so the architecture's "async-lsp 0.2.4 + lsp-types 0.97" is two incompatible type sets; re-evaluated if the framing layer grows past ~600 lines (E81) |
| **`tower-lsp`** | `0.20.0` (2023-08-11) | MIT OR Apache-2.0 | rejected | server framework, stale; architecture E5 already rejected it. (Its maintained fork `tower-lsp-server 0.24.0-rc.1`, 2026-09-11, is also server-only) |
| **`lsp-server`** (rust-analyzer's) | `0.10.0` (2026-07-16) | MIT OR Apache-2.0 | rejected as the client | gives framing + `Message`/`ReqQueue` (with explicit ids, which is why it was a real candidate) but is **synchronous, server-shaped** (`Connection::initialize_start/finish`, `IoThreads`), so an async engine would wrap it in a thread bridge; only ~200 of its lines would be reused while its request model would be discarded |
| **`gen-lsp-types`** | `0.11.0` (2026-07-28) | MIT | **deferred; watch list** | generated from the official metamodel (actively maintained, adopted by `tower-lsp-server` 0.24-rc.1); 36 stars / 1.05M downloads vs `lsp-types`' 14.2M recent. Take it only if LSP 3.18+ features are needed or `lsp-types` breaks (E82) |
| **`emmy_lsp_types`** | `0.1.0` (2025-10-14) | MIT | rejected | a 1-star fork of `lsp-types`; no evidence of maintenance |
| **`dap`** (dap-rs) | `0.4.1-alpha1` (2023-09-19; repo last commit 2024-02-16) | MIT OR Apache-2.0 | rejected | dead, alpha-labelled, no client transport |
| **`emmy_dap_types`** | `0.2.0` (2025-11-18) | MIT | rejected for now | types only (no `client.rs` — `server.rs` is present), 3-star fork, implements DAP **1.62** (verified `utils::get_spec_version`); fallback if the typed surface outgrows ~35 messages (E84) |
| **`dapts`** | `0.0.6` (2025-03-16) | MIT | rejected | types only, 0.0.x |
| **`dscode-dap`** | `0.1.0` (2026-04-23) | MIT | rejected | one release, 136 downloads; client+pool exists but no evidence of use; a dependency this young is a liability for the one subsystem whose failure loses a debug session |
| **`substrate-framing`** | `0.1.0` (2026-10-28) | **AGPL-3.0-only** | forbidden | the licence gate refuses it; it is also ~40 lines of `Content-Length` |
| **`process_control`** | `5.2.0` (2025-09-06) | MIT OR Apache-2.0 | rejected | resource *limits* with PID-reuse-safe termination, explicitly "not for security", and not a tree-kill; `win32job`+`rustix` are smaller and total |
| **`command-group`** | `5.0.1` (2023-11-18) | Apache-2.0 OR MIT | rejected | stale (winapi 0.3), already rejected by the step-5 record for the job runner |
| **`nucleo` / `nucleo-matcher`** (fuzzy path ranking) | 0.6.x / 0.4.x | MPL-2.0 | **forbidden** | `deny.toml` bans both by name; quick-open ranking is a TS view-model rule (§12.2). This is *why* the search UX split in §6 exists |
| **`tree-sitter` WASM (`web-tree-sitter`)** | 0.27.2 | MIT | rejected | a second parser runtime for the index would add a `.wasm` asset per grammar and an init cost; native wins for throughput (architecture E2 keeps WASM only as an editor fallback) |
| **SQLite `fts5` "external content" table over a source-text column** | — | — | deferred | keeping the full text in a non-FTS table plus `content=` is a third shape; the engine already owns file bytes on disk and `codedon-document` owns decoding, so contentless + bounded re-read is simpler (E87) |

### 2.3 What is *not* a version question

- **Whether the index lives in SQLite.** Yes — one engine, one file, disposable and rebuildable
  (§8.1 `index/code.db`); a second index engine would double the crash/recovery surface for a
  feature whose failure mode is "search is stale", not "data is lost".
- **Whether tree-sitter parses the editor.** No (E2): Lezer parses the editor, tree-sitter parses the
  *index corpus* offline and is allowed to be approximate.
- **Whether LSP servers are bundled.** No — detected, never bundled; adapters likewise (§4.1 E5/E6).
- **Whether search ranking is Rust.** Content and symbol ranking yes (FTS5 `bm25` + weights);
  quick-open path ranking no (TS view-model, per §12.2's nucleo ban).
- **Whether DAP ships in step 8.** This record says the *design and framing* land in step 8; the
  client is step 8b (E85).

---

## 3. `codedon-index` — design

### 3.1 Crate shape, dependency direction, and the purity seam

Per §3.2/§3.3 and §10 V1 ("`index` (query building)" is pure), the crate is layered:

```
codedon-index (library)
├── query      PURE: QuerySpec -> FTS5 MATCH string, bm25 weights, caps, path filters, ranking
│                    policy, snippet window arithmetic. No fs, no clock, no DB. (unit + proptest)
├── schema     PURE: the DDL strings, table/column names, the user_version for code.db
├── symbol     PURE half: tag-query capture -> SymbolRow (name, kind, container, line, byte range)
│                    + the language -> grammar + query id mapping
├── store      IO: rusqlite connection for code.db (writer + readers), migrations for code.db
├── walker     IO: codedon-core's `walk_entries` + `IgnoreProfile::index` (never a second walker)
├── parser     IO: tree-sitter parsers/queries (compiled once), rayon worker pool
└── indexer    IO: the job that ties walker -> parser -> store, consumes watcher events, emits events
```

DAG edges (all downward, `tools/check_dag.py` table extended):

- `codedon-index → codedon-model, codedon-core` (it needs the model's paths/ids and the **step-5**
  walker/fs boundary/watcher — the gate requires *that* walker, not a second one);
- `codedon-lsp → codedon-model, codedon-core, codedon-document` (fs boundary for edit safety; the
  document crate for UTF-16/byte positions);
- `codedon-dap → codedon-model, codedon-core, codedon-document`;
- `codedond → + codedon-index, codedon-lsp, codedon-dap` (the engine is the only composition root);
- `codedon-api` gains the search/LSP/DAP wire types but **no** dependency on the three crates —
  the engine maps their errors, exactly as it does for `codedon-core` (§3.2 rule 3, step-5 precedent).

**Purity is not ceremony here.** It is what makes the step-8 gate deterministic: `query` builds the
`MATCH` expression and the ranking parameters from a `QuerySpec` with no IO, so the search goldens are
`(QuerySpec, fixture rows) -> expected SQL/params`; `symbol` maps a captured query match to a row with
no parser dependency, so the "the TS grammar's query yields 0 definitions" bug (E79) is a unit test,
not an integration discovery.

### 3.2 `code.db`: schema, the three measured FTS5 shapes, tokenizers

`code.db` is a **separate file** from `codedon.db` (§8.1: `index/code.db  # FTS5 index — disposable,
rebuildable`). That is deliberate: the index has a different lifecycle (rebuild on version change,
delete on corruption, per-workspace), and its pragmas are tuned for bulk insert, not for the product's
transactional data (step-4 pragmas stay on `codedon.db`).

```
meta(key TEXT PRIMARY KEY, value TEXT)            -- schema_version, analyzer_version, built_at, root_key
files(id INTEGER PRIMARY KEY,                     -- the file list: quick open + search joins
      path TEXT NOT NULL UNIQUE,                  --   root-relative, the model's RootRelativePath
      lang TEXT NOT NULL,                         --   index language id (not the OS MIME type)
      size INTEGER NOT NULL, digest BLOB NOT NULL,--   sha256 of file bytes (step-5 FileDigest)
      mtime_ms INTEGER NOT NULL, indexed_at_ms INTEGER NOT NULL)
symbols(id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
      name TEXT NOT NULL, kind TEXT NOT NULL,     -- function|method|struct|enum|trait|class|...
      container TEXT,                             -- impl/class/module name, nullable
      line INTEGER NOT NULL, byte_start INTEGER NOT NULL, byte_end INTEGER NOT NULL)
body    USING fts5(path, body, content='', contentless_delete=1,
                   tokenize="unicode61 remove_diacritics 2",
                   prefix='2 3', detail=full)      -- paths + content, rankable, no stored text
names   USING fts5(name, content='', contentless_delete=1,
                   tokenize="unicode61 remove_diacritics 2 tokenchars '_$'",
                   prefix='2 3', detail=full)      -- symbol names, identifiers preserved
paths   USING fts5(path, content='', contentless_delete=1, tokenize="trigram")
```

Why this shape — the measured facts (all [MEASURED] on this host, §3.7):

| shape @20k files (33.7 MB text) | size | build | top-50 `bm25` | phrase | per-file update |
| --- | --- | --- | --- | --- | --- |
| stored-content FTS5 (`path, body` stored) | 69 MB | 0.90 s | 2.41 ms | yes | 0.040 ms/file |
| contentless `detail=full` | **21 MB** | 0.68 s | 2.54 ms | yes | 0.027 ms/file |
| contentless `detail=none` | 5 MB | 0.45 s | 2.21 ms | **refused** (`fts5: phrase queries are not supported (detail!=full)`) | — |
| Tantivy 0.27 | 21 MB | 0.34 s | **0.05 ms** | yes (positions) | 1.68 ms/file |

- **No body text is stored** (E87). Contentless + `contentless_delete=1` keeps DELETE working, which
  is what the watcher needs. The option was added in SQLite **3.43.0** [VERIFIED
  `sqlite.org/fts5.html` §4.4.2 "Contentless-Delete Tables"]; the bundled amalgamation reports
  `SQLITE_VERSION "3.54.1"` [VERIFIED `libsqlite3-sys-0.40.0/sqlite3/sqlite3.h`] and DELETE/INSERT
  succeeded in the measurement. Contentless is 3.3× smaller than stored content. `codedon-index` re-reads
  the **visible page** (≤ 20 files, bounded byte window through `codedon-core`'s fs boundary) to build
  snippet/highlight strings, so the FTS table never duplicates the user's source.
- `detail=full` for `body` even though it costs size: the difference between `full` (21 MB) and `none`
  (5 MB) at 20k files is 16 MB, and `detail=none` **refuses phrase queries** (measured error), which
  a code search wants (`"unsafe fn"`, `"SELECT id"`). 16 MB for phrase support in a disposable index
  is the right trade; the `names` table could use `detail=none` if phrase search over symbols is not
  wanted (it is not), and that is a step-8 measurement to confirm.
- `prefix='2 3'` is deliberate: symbol/path prefix queries (`parse_*`) are the common interactive
  case and FTS5's prefix index is what makes the measured 0.21 ms possible without a full scan.
- The `paths` **trigram** index exists only for substring path search ("open a file called *handler*").
  Measured cost: 20k paths (0.59 MB of path text) → 4 MB index (6.8× the text) and 0.06 ms for a
  substring query. The blow-up is real but the absolute size is small; it is *not* used for body
  content (that would be a 6.8× blow-up on 168 MB of source at 100k files).
- **`files.digest` is part of the index.** It is what makes the incremental path safe: a watcher event
  that does not change the digest is a no-op (no reparse), and a stale index entry is detectable.

**Tokenizers (E77).** `unicode61` treats `_` as a separator, so `parse_document` is indexed as
`parse` + `document`; a symbol query for the exact identifier silently matches both. Preserving `_`
changes the vocabulary materially (measured, 20k files: 40,188 → 181,963 distinct terms, 4.5×; at 5k
files 12,958 → 77,260, 6×) and makes the exact-identifier query exact (measured on one term: 24 loose
phrase hits → 2 exact hits). So: **two tokenizers, two tables** — `body` keeps `unicode61`
(natural-language-ish ranking, smaller vocabulary), `names` keeps identifiers intact with
`tokenchars '_$'`. The query layer emits the right `MATCH` per surface (a content query is never run
against `names`; a symbol query is never run against `body`).

**Queries are FTS5 `MATCH` strings built by the pure `query` module**, never concatenated at the call
site — the escaping rules (`"` doubling, operator quoting) are exactly the kind of thing an agent
writes wrong. `QuerySpec` covers: the term list with modes (`all|any|phrase|prefix`), the field
selection (`path|body|name|symbol`), the path/lang filters (**as bound parameters, not SQL
concatenation**: `JSON` arrays + `json_each` or a temp `IN` list, both measured-fast at this size),
the result caps and the boost weights.

### 3.3 Ranking and the two-phase result path

- **Content search** ranks `bm25(body, path_weight, body_weight)` — the `path` column is weighted
  above body text so a query hit in a file name outranks an incidental comment hit, and the weights
  live in `query` (pure, tested) not in SQL strings. `bm25` is measured to be the dominant *ranking*
  cost but not the dominant search cost (snippet is). The query is `ORDER BY bm25(...) LIMIT n` with
  `n = 50` files (the page is 20; 50 lets the UI scroll one page without another round trip).
- **Two-phase (E76):** phase 1 returns `(file_id, rank)` only — no snippets, no file join beyond
  `files.path`; phase 2 builds snippets for the visible page by reading the file bytes (bounded
  window, within `codedon-core`'s read cap) and locating the matched terms with the same tokenizer
  rules. Measured at 20k files: rank-only 2.4 ms vs rank+snippet-over-50 5.6 ms; with a 20-row page
  the snippet half is ~1/2.5 of that, and the *file read* is the only new cost (one 64 KB window per
  file, SSD).
- **Why not `snippet()` on the contentless table:** contentless FTS5 has no content to snippet. This
  is a feature: the editor shows the *current* file, not the indexed snapshot, and a stale index
  cannot produce a misleading snippet (the file's digest is in `files`; if it changed, the row is
  reindexed before the snippet is built — see §3.5).
- **Symbol search** ranks `bm25(names)` with a kind boost (definition kinds above references — the
  index stores definitions only; §3.4) and an exact-name boost: the `query` module expands an
  identifier-shaped term to `"exact" OR exact^*` so an exact match always outranks a prefix match.
- **Path search (quick open)** is *not* FTS5-ranked in Rust: it returns candidates (substring matches
  over `paths` or `files.path` with a cap), and the TS view-model ranks them (§6, E88).
- **No stemming, no synonyms, no phonetic matching**: source code is identifiers; Porter stemming
  would map `parser`/`parsing` but also `cache`/`caching`, and every one of those surprises a
  programmer. `remove_diacritics 2` keeps accented identifiers matchable, which is worth the small
  index cost.

### 3.4 Symbol extraction: tree-sitter, a grammar pack, and *our* queries

**Decision (E78/E79):** parse with tree-sitter 0.27.2 and extract symbols with **first-party tag
queries**, one per language, starting from the grammar's `queries/tags.scm` and corrected where it is
incomplete. Grammar selection is data (`language id -> {grammar, query, regex fallback}`), not a
`match` in the indexer.

Measured, single-threaded, release build, synthetic corpus (3,000 files / 4.82 MB; queries compiled
**once**):

| language | files | total | files/s | parse p50 / p95 | definitions found | references found | tag-query share of total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Rust | 595 | 201 ms | 2,961 | 0.18 / 0.27 ms | 9,519 | 0 | 39 % |
| Python | 608 | 318 ms | 1,913 | 0.32 / 0.51 ms | 9,120 | 5,327 | 28 % |
| Go | 574 | 213 ms | 2,699 | 0.24 / 0.36 ms | 8,610 | 31,222 | 29 % |
| C++ | 623 | 242 ms | 2,578 | 0.22 / 0.34 ms | 9,968 | 0 | 32 % |
| **TypeScript** | 600 | 523 ms | 1,147 | 0.68 / 0.97 ms | **0** | 0 | 17 % |

- **Parsing is cheap; query compilation is not.** The same corpus with `Query::new` inside the file
  loop (the obvious implementation) measured **153 files/s on Rust and 32 files/s on C++** — C++
  spends ~19 s compiling 623 identical queries. Compiled once, the C++ query costs 30.2 ms total and
  the corpus runs at 2,578 files/s. Per-language query handles are compiled lazily on first use and
  cached for the process lifetime.
- **The shipped `tags.scm` are not a product-grade extractor.** The TypeScript grammar's published
  query contains `function_signature`, `method_signature`, `abstract_class_declaration`,
  `interface_declaration`, … and **not** `function_declaration`, `class_declaration` or
  `method_definition` [VERIFIED full file read; MEASURED 0 definitions over 600 TS files]. Rust's,
  Python's and JavaScript's are usable; C/C++'s are thin; Go's captures many references (31k over 574
  files) which is why the extractor filters captures to `definition.*` only. The JavaScript query is
  the reference for what a complete one looks like (functions, classes, methods, arrow functions
  assigned to variables, doc-comment association).
- **The grammar crates do not expose their queries as Rust data** (they `include_str!` only
  `node-types.json`; `queries/*.scm` are not re-exported) [VERIFIED `bindings/rust/lib.rs`]. So the
  pack is `codedon-index/resources/queries/<lang>.scm`, vendored with the grammar's MIT licence and a
  provenance line, `include_str!`-embedded, and **tested per language** against fixture files whose
  expected symbols are written by hand.
- **Fallback is per language, not global** (architecture E2): the pack covers 16 of the 26 Lezer
  Tier-1 languages (JS/JSX, TS/TSX, Rust, Python, Go, C, C++, Java, JSON, HTML, CSS, PHP, YAML,
  Sass/SCSS, LESS, XML) plus Bash, C#, Ruby and Elixir as extras. The remaining Tier-1 languages have
  **only stale or no grammar crate**: Markdown (`0.7.1`, 2021), SQL (`0.0.2`, 2021), TOML (`0.20.0`,
  2022), Vue (`0.0.3`, 2022) — and Liquid, WAST and Lezer grammars have none at all. Those use a
  per-language regex set in `symbol` (pure, tested), and `files.lang` records which extractor produced
  the row so a later upgrade can reindex exactly those files. (`tree-sitter-jinja` `0.13.1` and
  `tree-sitter-angular` `0.9.2` are 2026 crates and are the first candidates when the fallback list is
  pruned.)
- **Symbol rows are definitions only.** References are not stored: "find references" is an LSP
  feature and must be served by the language server (the index is approximate by design); storing
  approximate references would produce a second, wrong answer to the same question.
- **Binary/build cost is real and recorded:** the 5-grammar measurement binary is **8.21 MB** without
  LTO/strip; grammar rlibs are 0.39 MB (Go) to 3.82 MB (C++). A 20-grammar pack with the workspace's
  `lto="fat"`, `codegen-units=1`, `strip="symbols"` profile is expected to add **~6–12 MB** to
  `codedond` [INFERENCE — a step-8 measurement, not measured here], and every grammar is a C build
  step (~20 `cc` invocations) on both CI platforms. That is why the pack is 20 languages, not all 143.

### 3.5 Incremental indexing and the walker

**One walker (gate G8-2).** The index does not configure `ignore` itself; it calls
`codedon_core::ignore::walk_entries(root, &IgnoreProfile::index(case_insensitive, max_filesize))` —
the profile the step-5 code already defines and measures (`hidden: true, parents: true,
require_git: true, follow_links: false, max_filesize: Some(..)`), with `FILTERED_DIRS`
(`.git/.hg/.svn/.bzr/.codedon`) filtered by the shared predicate. The index adds exactly two
filters of its own, both *policy* and both testable: `files.size <= index_max_filesize` (a second,
larger cap than the walker's display cap) and **secret exclusion** — a path or content classified by
`codedon_core::secret` is not indexed at all (§8.4 "index/search exclude"). The classification is
step 5's first-party classifier; the index must not grow its own.

**Initial build** is a job, not a request handler:

1. `BEGIN IMMEDIATE` on `code.db`; write `meta.analyzer_version` (grammar pack + query pack + schema
   version). A mismatch with the running binary is a **rebuild**, never a migration (the file is
   disposable).
2. Walk (step-5 `walk_entries`, 10k files ≤ 50 ms [MEASURED step 5]) → batches of ≤ 256 files.
3. Parse + extract in a bounded worker pool (`rayon` is **not** added: `tokio::task::spawn_blocking`
   with a semaphore of `min(4, cores-1)` keeps the index inside the engine's existing runtime and
   avoids a second thread-pool policy; each `spawn_blocking` parses a batch, not a file, so the
   per-file overhead disappears).
4. Insert into `files`/`symbols` and the three FTS tables in one transaction per batch
   (`contentless_delete=1` handles replacement), `PRAGMA optimize` at the end, then touch a
   `index.status` event.
5. Publish progress as `index.progress` events (coarse: files done/total every 250 ms or 2 %).

**Incremental updates** are driven by the step-5 event bus, not by a second watcher:

| event | action |
| --- | --- |
| `file.created` / `file.changed` (matching kinds) | if `payload.digest` equals `files.digest` → no-op (content hash, not mtime); else debounce 500 ms per path, then reparse and replace the row |
| `file.renamed` | one transaction: update `files.path`, re-insert `body`/`paths` rows, leave `symbols` untouched (a rename does not change definitions) |
| `file.deleted` | delete `files` row (cascade removes `symbols`), delete FTS rows by rowid |
| `SseGap` with `watcher_rescan`/`watcher_overflow`/`rescan_required` | **rescan** the workspace (the same walk), not a per-path guess; the index maps a gap to a full `files` diff so deletions are observed |
| workspace opened/closed | open/close the per-workspace `code.db` (lazy on first search if the index is cold; a cold index returns `index_not_ready` + a progress event, never an empty result pretending success) |

**Why digest-first debouncing.** The watcher is already debounced (200 ms) and coalesces bursts
(step-5: 300 writes → 21 events); a second debounce at 500 ms per path keeps a `cargo build` in a
watched `target/` from parsing the same file per touch, and the digest check makes the reparse
idempotent. The measured per-file FTS5 update is **0.027 ms** (contentless) and 0.040 ms (stored), so
the *parse* is the cost (≈ 0.34 ms/file for Rust including tags at 2,961 files/s), i.e. a 1,000-file
branch switch costs ~0.3 s of parse — acceptable for a background job, and the reason the indexer runs
at below-normal priority where the OS offers it (Windows `BELOW_NORMAL_PRIORITY_CLASS`, macOS
`QOS_CLASS_UTILITY`; the platform half is step 12, the `spawn_blocking` pool is the step-8 bound).

**Corruption and version changes are rebuilds.** `PRAGMA quick_check` on open only when the previous
close was unclean; any `SQLITE_CORRUPT`/`SQLITE_NOTADB`/unknown `analyzer_version` → delete the file,
rebuild, emit `index.rebuilt`. This is exactly the "disposable, rebuildable" promise of §8.1 and it
is testable (G8-8).

### 3.6 The file list is a first-class output

`files` is not an implementation detail of `body`: it is the **quick-open source** and the join for
every search result. It carries `path`, `lang`, `size`, `digest`, `mtime_ms`, `indexed_at_ms` — enough
for the palette to render a row without opening files. Consequences:

- Quick open does **not** re-walk: a cold palette over a warm index is one SQL query (ordered by path;
  the UI does the fuzzy ranking, E88) — measured path substring via the trigram index: 0.06 ms @20k
  paths.
- "Go to symbol" is `symbols` + `names`, joined to `files` — one index source, not one per language
  server (architecture: the index owns "go to symbol").
- A file whose digest changes but whose language is unknown still updates `files` (the palette shows
  it, the content index skips the body because there is no tokenizer policy for it).

### 3.7 Measured performance and the 100k extrapolation

**Host**: Windows 11 (10.0.26200), Intel i9-12900KF (16C/24T), 64 GB RAM. **Toolchain**: rustc 1.99.1,
release profile (`opt-level=3`), no LTO (the bench harness is not the product profile — the product
profile is *faster* per unit of work, so these are conservative).

**Corpus**: deterministic synthetic source files (mixed Rust/TS/Python/Go/C++-shaped text, 1.6 KB
average, 60 lines), generated in memory by the harness
(`fts5bench <files> 60`, `tsbench <files> 60 <queries-dir>`, `tantivybench <files> 60`), seed
`0x51ED2701`. This is **not** a real repository: it has realistic token/line shapes and no long lines,
which is the right shape for index-engine throughput and the wrong shape for pathological files.

| measurement | 5,000 files (8.4 MB) | 20,000 files (33.7 MB) | notes |
| --- | --- | --- | --- |
| FTS5 stored-content build | 223 ms (22,401 files/s) | 899 ms (22,253 files/s) | linear |
| FTS5 contentless `detail=full` build | 135 ms (37,106 files/s) | 682 ms (29,306 files/s) | |
| FTS5 contentless `detail=none` build | 78 ms (64,070 files/s) | 446 ms (44,859 files/s) | phrase queries refused |
| code.db size, stored content | 19 MB | 69 MB | after `wal_checkpoint(TRUNCATE)`; 2.05× text |
| code.db size, contentless | 7 MB | 21 MB | 0.62× text |
| `bm25` top-50, 20 %-DF term | 0.66 ms | 2.41 ms | posting list 1,919 → 7,850 rows |
| `bm25` top-50 + `snippet()` over 50 | 2.71 ms | 5.55 ms | snippet is ~2.3× the ranking cost |
| match-only (`count(*)`) | 0.05 ms | 0.17 ms | |
| symbol prefix (`names MATCH 'x*'`) | 0.08 ms | 0.21 ms | |
| trigram path substring | 0.04 ms | 0.06 ms | 4 MB index at 20k paths |
| single-file incremental (200-file batch) | — | 0.027 ms/file (contentless) / 0.040 (stored) | |
| Tantivy build | 264 ms | 339 ms | 59,073 files/s at 20k (94.8 MB/s) |
| Tantivy index size | 5 MB | 21 MB | |
| Tantivy `bm25` top-50 | 0.02 ms | 0.05 ms | no snippet equivalent measured |
| Tantivy incremental (200-file batch) | 2.21 ms/file | 1.68 ms/file | commit-dominated |

**Extrapolation to 100k files** (same 1.6 KB average → ~168 MB of text; build is linear, query cost
tracks posting-list length, which is linear in file count for a fixed DF fraction):

| quantity | 100k extrapolation | basis |
| --- | --- | --- |
| parse + tags, single-thread, mixed languages | **35–50 s** | 2,000–2,960 files/s measured (Rust best, TS worst) |
| parse + tags, 4-worker pool | **9–13 s** | ~4× on 16C/24T minus IO; *not measured* — a gate item |
| FTS5 insert, contentless | 2.5–4.5 s | 29–45k files/s measured |
| `code.db` size | **~105 MB** contentless / ~345 MB stored | 0.62× / 2.05× of text |
| content search p95 (rank + 20-row page snippets) | **12–18 ms** | 5.6 ms @20k for rank+50 snippets; posting lists ~5× longer |
| symbol search p95 | 1–2 ms | 0.21 ms @20k, linear in rows |
| quick-open candidate query | 0.3–1 ms | 0.06 ms @20k trigram |
| first-open cold index | "index_not_ready" + progress, never a wrong empty result | design |

**What this means for the architecture's numbers.** §10 V8 asks for "search over a 100k-file tree" as
a recorded budget. The measured numbers support a **50 ms p95 search budget** (4× headroom over the
extrapolation) and a **60 s cold-index budget single-threaded / 20 s with the worker pool**; both are
step-8 gate items with stored baselines (§8, G8-5/G8-7).

### 3.8 Security, limits, and the "index is not a scanner" rule

- The index reads through `codedon-core`'s fs boundary (canonical containment, symlink refusal,
  VCS/`.codedon` refusal) — it never calls `std::fs` directly, so a workspace cannot make the index
  read outside its root even with a crafted ignore file.
- **Secret exclusion is a filter, not a scan of the whole corpus**: `codedon_core::secret`'s
  classifier runs on the path first (cheap: `.env`, `id_rsa`, `*.pem`, `credentials`) and on content
  only for files the classifier marks by content rule. Excluded files are absent from `files`, so
  they cannot appear in quick open, search or symbol results (§8.4).
- Caps: `index_max_filesize` (default 2 MiB per file — bigger than the editor's 1 MiB write cap
  because reading is cheaper than writing), `index_max_files` (default 500k), `index_max_total_bytes`
  (default 2 GiB), per-batch memory bound. Exceeding a cap is a `index_limit` state reported in
  `GET /v1/index/status`, not a silent truncation.
- Binary files: the step-5 "NUL in the first 8 KiB" sniff decides; binaries are in `files` (so the
  palette shows them) and excluded from `body` (their token stream is noise).
- The index job is cancellable and resumable: cancellation commits the batches already written and
  records `meta.built_at` as partial; the next search triggers a continuation.

### 3.9 Tests (the Rust half of G8)

- `query` proptests: arbitrary `QuerySpec` → MATCH string parses as valid FTS5 syntax (round-tripped
  through a real in-memory FTS5 table in the test), no term can escape quoting, caps can never be
  zero-or-unbounded.
- Symbol goldens per language: fixture file → expected `(name, kind, container, line)` set; the
  TypeScript fixture is the regression test for E79 (it must find `function`/`class`/`method`).
- Schema goldens: `code.db` created from a fresh file has exactly the tables/columns/`user_version`
  expected; a DB from an unknown analyzer version is deleted and rebuilt (never migrated).
- Incremental suite: apply a scripted watcher-event sequence (create → change-same-digest →
  change-different-digest → rename → delete → gap) to a fixture tree and assert the index rows after
  each step — the index equivalent of step 7's conflict matrix.
- Secret/limit suite: `.env`/`id_rsa`/binary/oversize/ignored files are absent from all three
  surfaces; a symlink to a file outside the root is refused by the boundary (step-5 suite reused).

---

## 4. `codedon-lsp` — design

### 4.1 Why not `async-lsp`, and what replaces it (E81)

The architecture (§4.1 E5) chose `async-lsp 0.2.4` + `lsp-types 0.97` for "protocol plumbing" and
kept the product logic. Two verified facts break that pairing:

1. **`async-lsp` 0.2.4 cannot cancel an outgoing request.** `ClientSocket::request::<R>(params)`
   constructs `AnyRequest { id: RequestId::Number(0), .. }`, hands it to the main loop, and the loop
   assigns the real id (`self.outgoing_id += 1`) inside its own `HashMap` — the caller never sees the
   id [VERIFIED `src/lib.rs:739-761`, `:604-621`]. `$/cancelRequest` is a *client→server* notification
   carrying that id, so a client built on this API **cannot** send one. The only cancellation the crate
   implements is for *incoming* requests (`concurrency::Concurrency`, issue #26). Step 7's CM6 adapter
   is specified to abort an in-flight completion on a new keystroke (`lsp_cancel` in its §4.10); that
   cannot be honoured.
2. **It pins `lsp-types = "0.95.0"` with a comment about gluon-lang/lsp-types#284** [VERIFIED
   `Cargo.toml`], so a crate that also depends on `lsp-types 0.97` gets **two different
   `lsp_types::Uri` types** and cannot pass one to the other. The architecture's own dependency table
   (§12.1) lists `lsp-types 0.97` as the payload crate.

The alternatives were measured against the requirement set:

| option | cancellation | types | async fit | cost |
| --- | --- | --- | --- | --- |
| `async-lsp` + re-exported `lsp-types 0.95` | **no** | 0.95 (`url::Url`) | yes (tower/futures) | least glue, but the product feature is missing |
| fork/vendor `async-lsp` and add `request_with_id` | yes | 0.95 | yes | a vendored 34 KB `lib.rs` + 8 modules to maintain (and `deny.toml` forbids git deps, so it must be vendored like `terminald`) |
| **first-party JSON-RPC layer + `lsp-types 0.97`** | **yes** (we own ids) | 0.97 | yes (tokio tasks + channels) | ~450 lines shared with DAP; framing tests; no new stale dependency |
| `lsp-server 0.10` + thread bridge | yes (`Outgoing::register` exposes `Request`) | none (bring your own) | no (sync) | a thread + channels for an async engine |

**Decision: first-party.** `codedon-lsp::jsonrpc` implements the base protocol once and is `pub(crate)`
re-exported for `codedon-dap` (or moved to a tiny `codedon-jsonrpc` module inside `codedon-lsp` and
`pub use`d — the crate boundary is a step-8 implementation choice; the *decided* fact is
**one implementation**, because DAP and LSP share the framing and the request registry shape exactly,
which is what §4.1 E6 already says about DAP's framing "same code shape as the LSP client"):
`Content-Length: N\r\n\r\n<bytes>`, `BufReader`/`AsyncReadExt`, explicit `RequestId` allocator, a
`HashMap<RequestId, PendingRequest>` of oneshots + deadlines, `$/cancelRequest` on drop/timeout,
a frame-size cap, and a typed dispatch trait implemented by each protocol. Rejection is falsifiable:
if the layer exceeds ~600 lines or the fake-server suite finds a framing bug class we cannot test, take
`async-lsp` and accept no cancellation (revisit conditions in §9).

### 4.2 Transport, framing, cancellation, limits

- **Transport**: `tokio::process::Command` with `stdin/stdout` piped, `stderr` piped to the engine's
  log (a server's stderr is diagnostics gold — `rust-analyzer` logs there); **no shell**, argv-only.
  The framing layer is transport-agnostic (`AsyncRead + AsyncWrite`), which is what lets DAP add TCP
  for codelldb (§5.2) without a second implementation.
- **Framing rules** (each a golden test): `Content-Length` case-insensitive header name, optional other
  headers (`Content-Type`) ignored, `\r\n\r\n` separator, body exactly N bytes, UTF-8 JSON, maximum
  frame **32 MiB** (a malicious/broken server cannot OOM the engine; a legitimate `initialize` result
  or a big `publishDiagnostics` is orders of magnitude smaller), **no** `Content-Length` → protocol
  error → kill the server and report `lsp_server_failed` with the bytes captured (bounded).
- **Request cancellation** is first-class: `Client::request::<R>() -> RequestFuture<R>` owns its
  `RequestId`; dropping the future (or `timeout`) sends `$/cancelRequest` for that id (best effort,
  once) and removes the pending entry; a late response for an unknown id is ignored and counted
  (`lsp.stale_responses` metric). Per-request deadline defaults: interactive (hover/completion/
  signature/definition/references) **5 s** (the previous engine's `lsp_timeout`), lifecycle
  (`initialize`, `shutdown`) **30 s**, `textDocument/rename`/`codeAction` **10 s**. A deadline is
  `lsp_timeout` with details `{method, elapsed_ms, server}`.
- **Backpressure**: outgoing requests are bounded by a semaphore (default 32 in flight per server); a
  request that cannot start within 250 ms is coalesced/refused by the caller (the engine never queues
  interactive requests unboundedly). Notifications are ordered (LSP requires `didOpen` before
  `didChange`; the writer task is a single ordered queue).
- **Server→client requests** are handled by a `ServerToClient` dispatch: `workspace/configuration`
  (answer from the project config), `client/registerCapability`/`unregisterCapability` (record; the
  capabilities we advertise are fixed, so a registration for something we did not advertise is
  logged and accepted only for dynamic watch/diagnostic kinds), `window/workDoneProgress/create`
  (returns a token, routes progress to `lsp.progress` events), `window/showMessageRequest`
  (**refused** with a typed answer: the engine does not own UI; the UI shows the message from
  `window/showMessage` notifications instead), and—**the one that matters for edit safety**—
  `workspace/applyEdit`: the engine **refuses to apply a server-initiated edit directly**; it turns
  it into the same preview/apply plan a user-initiated rename produces and returns `applied: false`,
  so a server cannot write files behind the edit-safety gate (§4.7).
- **`$/cancelRequest` and `$/progress`** are the only `$`-methods handled generically; unknown
  `$`-notifications are ignored (spec), unknown request methods get `MethodNotFound`, which is what
  keeps a server from stalling the loop.

### 4.3 Client pool and process supervision (E83)

Architecture bounds: **5 servers per root, 5 total, LRU, idle reap, process-tree kill**. Design:

- The pool key is `(workspace, language_id)`; two workspaces never share a server (a server's
  workspace root is its identity), and one workspace runs at most one server per language.
- Language → server resolution: the workspace's `languages.toml`/settings map (e.g. `rust ->
  rust-analyzer`, `typescript -> typescript-language-server`, `python -> pyright`, `go -> gopls`,
  `c/cpp -> clangd`), with a per-server `root_patterns` (`Cargo.toml`, `package.json`+`tsconfig.json`,
  `pyproject.toml`/`setup.py`, `go.mod`, `compile_commands.json`/`CMakeLists.txt`) so a monorepo runs
  one server per project, not one per workspace.
- Spawn (Windows): `Command::new(argv[0]).args(...).kill_on_drop(true)`; immediately
  `Job::create()` + `limit_kill_on_job_close()` + `assign_process(child.raw_handle())`. The Job is
  stored beside the child; dropping/reaping it kills the whole tree (Job Objects terminate on handle
  close). `creation_flags(CREATE_NO_WINDOW)` so no console flashes.
- Spawn (Unix): `Command::process_group(0)` puts the server in its own group; kill is
  `rustix::process::kill_process_group(pid, SIGKILL)` by the group id — no `unsafe`, no
  `codedon-platform` crate needed at step 8. (The step-5 record's plan to put tree-kill in
  `codedon-platform` remains for the *job runner*; this record shows it is **not** a step-8
  dependency, E83.)
- **Crash handling**: the reader task ends → `wait()` reports the exit → the pool marks the entry
  `Failed { code, stderr_tail }`, publishes `lsp.server_changed`, and **never restarts silently**
  (§2.4's rule for adapters applies to servers too); an interactive request that was in flight gets
  `lsp_server_failed`. A user action (or the next request after a 30 s backoff) restarts.
- **Idle reap**: 10 min without a request → `shutdown`/`exit` handshake (bounded 2 s) → tree kill →
  remove from the pool. Reap runs on a 60 s tick.
- **Memory**: the previous engine measured 0.17–0.20 GiB for a trivial crate and documented
  0.5–2 GiB realistic (§4.1 E5). The pool therefore also has a **total RSS guard**: sample each
  server's working set every 60 s (Windows: `win32job::query_basic_and_io_accounting_info` or
  `GetProcessMemoryInfo` via `win32job::utils`; macOS: `task_info` through a `cfg` module — the
  platform half is step 12, the sampling *decision* and the log/telemetry are step 8) and reap the
  least-recently-used idle server when the pool exceeds `lsp_max_total_rss` (default 3 GiB).

### 4.4 Registry, detection, configuration (E89)

**Servers are detected, never bundled** (§4.1 E5's product logic; the same rule as DAP adapters).
The registry is data, shipped as TOML and overridable by user settings:

```
[[server]]
id = "rust-analyzer"
languages = ["rust"]
argv = ["rust-analyzer"]
version_argv = ["rust-analyzer", "--version"]
root_patterns = ["Cargo.toml", "rust-project.json"]
install_hint = "rustup component add rust-analyzer"
```

Detection algorithm per candidate server:

1. **Explicit setting** (`lsp.servers.rust-analyzer.path`) wins.
2. **PATH**: `which::which_all` (MIT; handles `PATHEXT`, `.EXE`, and returns duplicates so the first
   usable wins) — then **known directories**, because GUI-launched apps get a different environment:
   - Windows: `%APPDATA%\npm`, `%USERPROFILE%\.cargo\bin`, `%USERPROFILE%\scoop\shims`,
     `%LOCALAPPDATA%\Programs\...`, plus the `.cmd` resolution rule below.
   - macOS: `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `~/.cargo/bin`,
     `~/.local/bin`, and **the login shell's PATH is not inherited by a Finder-launched app**
     (launchd's default PATH is `/usr/bin:/bin:/usr/sbin:/sbin`), so the probe list is not optional.
3. **Probe**: run `version_argv` with the job runner's caps (3 s, tree-kill on timeout, capped
   stdout/stderr) and cache the result for 60 s (architecture's measured policy); a probe failure is
   `Unavailable { reason }`, never "not installed".
4. **Windows npm shims are `.cmd` files.** Running a `.cmd` requires `cmd.exe /C`, which reintroduces
   shell parsing (an argv-only product rule violation waiting to happen). The registry therefore
   prefers, in order: a native binary; a `node <resolved .mjs/.js>` invocation computed from the npm
   package layout (`node_modules/typescript-language-server/lib/cli.mjs`); a `.cmd` **only** with an
   argument-quoting test (`--version` with a path containing `&`, spaces and a quote) that the gate
   covers. The same rule applies to Python console scripts (`pyright.exe` shims, `Scripts/*.exe`).
5. **Never** executed before workspace trust: detection *finds and probes* (`--version` is a
   non-project-touching probe for the servers we ship), but a server is **started** only for a trusted
   workspace (G8-14). A server that would execute project code (rust-analyzer runs `cargo check` →
   `build.rs`, clangd runs nothing but reads, pyright runs nothing, gopls runs `go list`) is precisely
   why the trust gate exists.

**Configuration** is layered like settings (§8.3): compiled defaults < registry TOML < user
`settings.json` < workspace `.codedon/workspace.json` < session overrides. A per-server
`initializationOptions`/`settings` JSON object is passed through verbatim (the engine does not model
every server's options — that is the honest boundary: the schema is the server's, and the UI shows a
JSON editor with validation only for *our* envelope). The project-config file the previous engine had
(validation + server order) is replaced by the layered settings: same capability, one source of truth.

**Capabilities advertised** (client→server, `initialize`): `textDocument.{hover, completion
(snippetSupport, insertReplaceSupport, documentationFormat [markdown, plaintext], resolveSupport),
signatureHelp, definition (linkSupport), references, documentSymbol (hierarchicalDocumentSymbolSupport),
rename (prepareSupport), codeAction (resolveSupport, codeActionLiteralSupport, isPreferredSupport),
formatting, publishDiagnostics (versionSupport, relatedInformation, tagSupport)`, `workspace
.{configuration, workspaceFolders, didChangeConfiguration, applyEdit}`, `window.{workDoneProgress,
showMessage}`, `general.positionEncodings = ["utf-16"]`.
**Not advertised deliberately**: `semanticTokens` (Lezer owns colour — architecture E2), `inlayHint`
(deferred), `workspace/symbol` (the index owns "go to symbol"; a second symbol source would disagree
with it), `documentHighlight`, `foldingRange` (CM6/Lezer owns folding), `codeLens` (Phase 2).

**Position encoding** (step-7's §4.10 hand-off): the engine advertises `utf-16` and reads the
server's `InitializeResult.capabilities.positionEncoding`. If the server answers `utf-8`, **the engine
translates once** using `codedon-document`'s `LineIndex` (it has the bytes); if it answers `utf-32` or
anything else, the server is refused with `lsp_server_failed` (details `position_encoding`). The UI
never sees a non-UTF-16 position. This discharges step-7 §13 item 6 with a real server, and the
translation is a goldens test against `--fake-lsp` in both modes (G8-9).

### 4.5 Diagnostics and document synchronisation

- **Sync mode**: incremental (`TextDocumentSyncKind::INCREMENTAL`) with `didOpen`/`didChange`(ranged)/
  `didClose`/`didSave`. CM6 emits a change per keystroke and step-7 already specifies coalescing; the
  engine coalesces **again** (16 ms window, at most one `didChange` in flight per document) and
  records the document `version` it sent. A server's `publishDiagnostics` carries a `version`; a
  diagnostic set for a stale version is **kept but marked stale** rather than applied to the wrong
  text (the UI applies by version, step-7 §4.10).
- **Diagnostics route**: `publishDiagnostics` → engine normalises ranges from the server's encoding to
  UTF-16 (`codedon-document`) → publishes `lsp.diagnostics` SSE event
  `{ workspace, path, document_version, diagnostics: [{range, severity, source, code, message,
  related_information?}], truncated }`. Bounded (max 1,000 diagnostics per publish; the rest is a
  `truncated: true` count) so a pathological server cannot flood the SSE ring.
- **Diagnostics are pull-capable later**: the design keeps the position that the *push* path is what
  step 8 ships; `textDocument/diagnostic` (pull) is a revisit if a server only supports pull (pyright
  supports push, basedpyright too; clangd supports both).

### 4.6 Edit safety (`base_sha256`, stale/outside-root refusal)

This is the part of the previous engine the architecture explicitly calls valuable (§4.1 E5), and it
becomes a two-step protocol on the wire:

1. **Preview** — `POST /v1/lsp/edit/preview` with `{workspace, request: Rename{document, position,
   new_name} | CodeAction{...} | Format{...}}`. The engine asks the server, receives a
   `WorkspaceEdit`, and **does not write**. It converts every `TextEdit` into an absolute
   root-relative range using `codedon-document` (UTF-16→byte), reads each target file's current
   `sha256` through the fs boundary, refuses targets that are outside the root, in `.git`/`.codedon`,
   or secret-classified, and returns a **plan**:

   ```
   LspEditPlan {
     plan_id: "plan_<uuidv4>",            // single-use, 60 s TTL, bound to workspace + document version
     title: String,                        // what the server called it ("Rename `foo` to `bar`")
     edits: [ { path: RootRelativePath, base_sha256: String,
                change: FullReplace{ text } | Ranged{ edits: [ {byte_start, byte_end, new_text} ] },
                creates: bool, deletes: bool } ],
     total_bytes: u64,                     // bounded: 8 MiB default
     refused: [ { path, reason: "outside_root"|"vcs"|"secret"|"not_found"|"too_large" } ],
   }
   ```

2. **Apply** — `POST /v1/lsp/edit/apply {plan_id}`. Under the engine's write lock (the same lock the
   editor's save path uses, so a save and a rename cannot interleave): for each target, re-read and
   compare `sha256` to `base_sha256`; **any mismatch aborts the whole sweep with `lsp_edit_stale`**
   (details: the first stale path + its current digest) before a byte is written — the plan is
   re-previewable. Then write each file atomically (`atomic-write-file`), and on any write failure
   **roll back the files already written** from the in-memory originals (bounded by `total_bytes`; a
   rollback failure is a typed `internal` with the list of files whose state is unknown — the honest
   report). Plan is consumed on success or on abort (single-use).

   `workspace/applyEdit` from a server (§4.2) is converted into this same plan and answered `applied:
   false`, so there is exactly one write path.

   Cross-file creates/deletes (`ResourceOperation`) are **supported only inside the root and only for
   `Rename`/`Create`/`Delete` file operations** the server prefixed a `documentChanges` with (the
   previous engine had 11 tests here); `FailCloses`/unknown operations are refused in the plan's
   `refused` list, never applied partially.

3. **Stale/outside-root refusals are the gate**, not an exception: G8-12 asserts `lsp_edit_stale`
   (file changed between preview and apply), `lsp_edit_target_refused` (outside root, `.git`,
   secret), rollback (second file's write fails after the first succeeded — simulated by a
   permission-denied fixture), TTL expiry, double-apply refusal, and "server-initiated applyEdit never
   writes".

### 4.7 Performance budget (the two hops)

Step 7's G7-10 is p95 ≤ 120 ms keystroke → list painted with `--fake-lsp`. Step 8's contribution is
the engine half: request → server → engine → response. The measured step-7 design already pins
UTF-16 positions, coalesced `didChange`, and in-flight abort. Step 8 adds:

- per-request overhead target: **≤ 1.5 ms engine-side** for hover/completion (id allocation, JSON
  serialise/deserialise, position mapping) — measurable with the fake server (`--fake-lsp` responds
  instantly) and a criterion bench on the pure mapping + framing layer;
- fake-server latency harness: the fake sleeps a configurable `--delay-ms` per method, so the gate can
  assert the *engine* does not add more than its share (G8-15) and that a second keystroke's request
  aborts the first (counted by the fake: it receives `$/cancelRequest` for method X id N).
- The previous engine measured warm hover at 2.8 ms end-to-end for rust-analyzer [PAIR]; the new
  budget is set from the *change* (the extra hop in the new architecture is measured by step 7, not
  assumed here).

---

## 5. `codedon-dap` — design (step 8b, E85)

### 5.1 Scope and crate decision

Architecture §14 puts DAP in **Phase 2** ("after step 10: … DAP"), while §3.1/§3.3 list
`codedon-dap` in the crate layout and §2's process diagram shows DAP children. The honest reading: the
*crate boundary and client design* are decided now (this record), the *implementation* is **step 8b**
(next to step 8, not inside it), because:

- step 8's gate is already large (index goldens + LSP fake matrix + completion p95);
- DAP's product value is only reachable after the editor (step 7) and a "run/debug" surface (step 9/10
  territory: terminal/`runInTerminal` needs terminal sessions);
- the framing layer (§4.1) is shared, so building DAP later costs no re-architecture.

**No crate (E84).** The used surface is ~35 requests/events, all JSON-shaped:
`initialize`/`launch`/`attach`/`setBreakpoints`/`setFunctionBreakpoints`/`setExceptionBreakpoints`/
`configurationDone`/`threads`/`stackTrace`/`scopes`/`variables`/`evaluate`/`continue`/`next`/`stepIn`/
`stepOut`/`pause`/`disconnect`/`terminate`/`source`/`loadedSources`/`modules`/`setVariable`/
`terminateThreads`/`restart` + events `initialized`/`stopped`/`continued`/`exited`/`terminated`/
`output`/`breakpoint`/`module`/`thread`/`invalidated`/`memory`. Types are first-party (`dap/types.rs`,
~600 lines with `Option`/`#[serde(default)]` and a `Value` passthrough for vendor extensions); DAP has
no formal trait-based registry like `lsp-types`, so hand-rolling is not a tax compared to the LSP side.
DAP spec version: the official `debugAdapterProtocol.json` (192 definitions) is the reference; the
crate states which schema snapshot it implements in `meta` so a future bump is a recorded change
[candidate fallback `emmy_dap_types 0.2.0` implements DAP 1.62 and is types-only — E84].

### 5.2 Transport: stdio **and** TCP

Measured/verified adapter transports (this is why one transport is not enough):

| adapter | how it speaks DAP | evidence |
| --- | --- | --- |
| `lldb-dap` | **stdio** | LLVM's `lldb-dap` README: implements DAP, launched by the client with stdin/stdout as the channel [VERIFIED README] |
| `debugpy` | **stdio** via `python -m debugpy.adapter` | the package ships `src/debugpy/adapter/__main__.py` [VERIFIED repo tree] |
| `dlv` | **stdio** via `dlv dap` (TCP with `-l`) | `dlv dap` is the DAP server command; v1.27.2 [VERIFIED release + docs] |
| `codelldb` | **TCP** (the extension starts `codelldb` as an adapter server and connects) | [UNVERIFIED — the exact flag could not be confirmed from the repo's README; **step 8b must read the installed adapter's CLI**]. The design must therefore support TCP. |

So `Transport` is an enum: `Stdio { child } | Tcp { listener_or_stream }`, and the JSON-RPC layer takes
`AsyncRead + AsyncWrite` (§4.2) — one framing implementation, two transports, which is exactly the
"same code shape" the architecture predicted. For TCP: the engine **binds a loopback ephemeral port
itself and hands the port to the adapter** where the adapter accepts a host/port (`--port N`), never
connecting to a user-specified address; a DAP adapter must not be reachable from off-host.

### 5.3 Adapter detection, versions, licences (E93)

Same registry/detection machinery as §4.4 (one code path: `codedon-lsp::detect`), different data:

| adapter | detection | version (2026-12-02) | licence | notes |
| --- | --- | --- | --- | --- |
| `lldb-dap` | PATH, `llvm-*/bin`, Xcode CLT path, VS Code LLVM extension dir (**user-configured**) | LLVM **23.1.7** | Apache-2.0 WITH LLVM-exception | ships with LLVM; **stdio** [VERIFIED README]; detected only → **not in `Cargo.lock`/`deny` graph**; the licence is recorded in the registry metadata so the UI's "third-party components" view is honest |
| `codelldb` | user setting only (it lives in a VSIX) | **v1.12.3** (2026-08-23) | MIT | **TCP** [UNVERIFIED flag — §13 #6]; its LLDB is bundled inside the adapter, so the *adapter* is the licence boundary |
| `debugpy` | `python -m debugpy` probe | **1.8.22** (PyPI) | MIT | **stdio** via `python -m debugpy.adapter` [VERIFIED repo tree]; Python ≥ 3.10 (verified `requires_python`) |
| `dlv` | PATH, `~/go/bin` | **v1.27.2** (2026-09-09) | MIT | `dlv dap`; stdio default, TCP with `-l` [VERIFIED release; flags from the DAP-server docs — unverified in this pass] |

**Never bundled** (§4.1 E6): a bundled LLDB is a large, signed, platform-specific artifact; the UI shows
"not installed" with the registry's install hint (`xcode-select --install`, `pip install debugpy`,
`go install github.com/go-delve/delve/cmd/dlv@latest`, …).

### 5.4 Session machine, requests, and the reverse-request boundary

State machine: `Created → Initializing → Configured → Running ⇄ Stopped → Terminated | Disconnected |
Failed`, with the DAP handshake order enforced (`initialize` → `initialized` event →
`setBreakpoints*` → `configurationDone` → first `stopped`/`exited`). Every request has a deadline
(5 s interactive, 30 s `launch`/`attach`/`disconnect`) and the session records the adapter's stderr
tail for failure messages.

- **Breakpoints**: per `(session, source path)`; the engine maps a path to the adapter's
  `source.path` using the workspace root, sends `setBreakpoints` with `sourceModified: false` and the
  *current* digest (so a stale breakpoint is visibly stale), and stores the adapter's verified/line
  adjustments to report back (`breakpoints: [{requested_line, verified_line, verified}]`).
- **Stack/scopes/variables**: `threads` → `stackTrace(startFrame, levels ≤ 20)` → `scopes(frameId)` →
  `variables(ref, filter, start, count)`; each response is capped (variables ≤ 200/ref per page, string
  values truncated at 64 KB with an explicit `truncated` flag) — a debugger can return megabytes, and
  the SSE ring has a 64 KiB frame cap (`crates/core/src/event.rs MAX_FRAME_BYTES`), so paged reads are
  mandatory, not an optimisation.
- **Evaluate**: `evaluate(expression, frameId?, context)` with `context` from the UI (`watch`/`repl`/
  `hover`); the result is rendered by the UI (never executed by the engine; the *adapter* evaluates in
  the debuggee — that is the user's own code and their chosen adapter).
- **Reverse requests** (`runInTerminal`, `startDebugging`): **refused with a typed error** until step 9
  (terminal sessions) and step 10 (child sessions) exist — the adapter gets a JSON-RPC error
  `-32601` with a clear message, the session continues with the debuggee's stdio going to the
  adapter's configured default. This is a deliberate, documented limitation, not a silent hang; the
  fake adapter's `runInTerminal` test asserts the refusal (G8-17).
- **Termination**: `disconnect` (graceful) → `terminate` (if supported) → tree-kill the adapter and
  **the debuggee**: dlv/lldb-dap spawn the debuggee themselves, so the adapter's process tree is the
  debuggee's tree — the Job Object/process group from §4.3 covers it. A `terminate` that times out is a
  tree-kill plus `dap.terminated` with `forced: true`.

### 5.5 Safety: debugging is arbitrary code execution (E96)

`launch` runs a program the user chose, with the user's privileges, often built from the workspace. That
makes DAP a **trust-gated** capability like the agent fs gate:

- a session can be created only for a **trusted** workspace (§8.2/step-5 trust record);
- `launch` requires an explicit user action per session (never auto-launched by a file open, a test
  discovery, or an agent), and the first session in a workspace shows the "this runs code from this
  workspace" confirmation;
- the adapter process gets a **scrubbed environment** (no engine token, no `CODEDON_*` secrets; the
  allowlist plus the session's own `env`), and `cwd` is the workspace root;
- `attach` by `pid` requires the user to type the pid (no "attach to any process" browsing surface in
  step 8) — attaching to an arbitrary process is a privilege boundary this step does not widen;
- the adapter's stdout/stderr are captured bounded, and any *engine* log line containing user env
  values is redacted by the existing policy.

---

## 6. Search UX and the API surface (contract revision 5)

### 6.1 Three surfaces, three ranking rules (E88/E94)

| surface | source | ranking | default caps | cancellation |
| --- | --- | --- | --- | --- |
| **Quick open** (Ctrl-P) | `files.path` (+ trigram substring) | **TS view-model** (fuzzy, recency from `recent_files`, path depth); engine returns candidates only | 200 candidates, query < 2 chars → recent files | drop the request (no engine work beyond one query) |
| **Content search** | `body` FTS5 | `bm25` with path column weighted; phrase > all > any | 50 files × 20 shown, page snippets on demand; `total_hits` capped at 10k with `truncated` | HTTP disconnect → `CancellationToken` → FTS5 interrupt; in-flight `$/cancelRequest` for any LSP-backed part |
| **Symbol search** | `names` FTS5 (+ `symbols`) | exact name > prefix > tokenized; kind boost; same-file boost | 100 symbols | as content |

Quick-open ranking is TS *because* `deny.toml` bans the two best Rust fuzzy matchers (`nucleo`,
`nucleo-matcher`, MPL-2.0) and §12.2 already decided "palette ranking is a TS view-model". This record
*writes down the consequence*: the engine's quick-open route must be cheap and must not attempt to
replicate a score the UI owns; it returns a candidate list and the UI ranks/renders. The candidate
query is the measured trigram substring (0.06 ms @20k paths) plus a recency merge from
`codedon.db.recent_files` — two indexed reads, no walk.

**Why content search is not FTS-ranked across the LSP.** A language server also answers
`workspace/symbol` and (some) reference queries; the index owns "search the text", the server owns
"semantic navigation". Mixing them would give two disagreeing symbol lists; the architecture's E2
("the index parses for search and go-to-symbol") is the single owner.

### 6.2 Caps, cancellation and result honesty (E94)

- Every response carries `truncated: bool` + `total_estimate` where it is known; a search never
  silently drops results. `total_hits` is exact up to the cap and reported as `>= N` beyond it
  (FTS5 `count(*)` is cheap — measured 0.17 ms @20k — so it can be exact within the cap).
- Cancellation: the shell aborts the `invoke`/fetch on a new keystroke; the engine observes the request
  future being dropped (axum cancels the handler) and cancels the `CancellationToken`; FTS5 gets an
  interrupt callback (`rusqlite::InterruptHandle`) so a long `MATCH` stops within the next row batch.
  The LSP side additionally sends `$/cancelRequest` (engine-owned ids, §4.2).
- No whole-file scans on the keystroke path (step-7 E3): quick open reads `files`; content search is
  debounced 150 ms in the UI and 100 ms in the engine (a keystroke burst is one search); nothing calls
  the walker.

### 6.3 Contract revision 5 — exact additions

Step 7's revision 4 is in the working tree, so this is **revision 5** (additive; a revision bump
because the event and error vocabularies are closed and clients are fail-closed).

```
# index
GET  /v1/index/status            -> IndexStatus { state: "cold"|"building"|"ready"|"degraded"|"limit",
                                    files_indexed, files_total, bytes_indexed, built_at,
                                    analyzer_version, limits: {max_files, max_file_bytes, max_total_bytes} }
POST /v1/index/rebuild           -> IndexRebuildResponse { job: JobId }          # 202, idempotent

# search
POST /v1/search/content          -> ContentSearchRequest { workspace, query, mode: "all"|"any"|"phrase",
                                    langs?: [..], path_glob?: String, case_sensitive?: bool,
                                    limit_files?: u16 (<=100), cursor?: String }
                                    -> ContentSearchResponse { hits: [SearchFileHit {
                                         path, lang, score, matches: u32,
                                         snippets?: [Snippet { line, column_utf16, ranges, preview }] }],
                                       truncated, total_hits, duration_ms, cursor? }
GET  /v1/search/symbols?workspace&q&kinds=&limit  -> SymbolSearchResponse { hits: [SymbolHit {
                                    path, name, kind, container, line }], truncated, duration_ms }
GET  /v1/search/paths?workspace&q&limit           -> PathSearchResponse { candidates: [ { path, lang } ],
                                    truncated }                                  # UI ranks

# lsp
GET  /v1/lsp/servers             -> LspServersResponse { servers: [LspServerEntry {
                                    id, languages, state: "not_installed"|"available"|"starting"|
                                    "ready"|"failed"|"reaped", version?, pid?, install_hint?,
                                    last_error?, rss_bytes? } ] }
POST /v1/lsp/servers/{id}/restart-> LspServersResponse (that entry)
POST /v1/lsp/request             -> LspRequest { workspace, method: "hover"|"completion"|"signature"|
                                    "definition"|"references"|"documentSymbol"|"formatting",
                                    document: DocumentRef { path, version }, position? {line, character},
                                    context?: Value } -> LspRequestResponse { result: Value,
                                    cancelled: bool, duration_ms }
POST /v1/lsp/edit/preview        -> LspEditPreviewRequest { workspace,
                                    action: Rename{document, position, new_name} |
                                            CodeAction{document, range, kind?, index} |
                                            Format{document} }
                                    -> LspEditPlan (above)
POST /v1/lsp/edit/apply          -> LspEditApplyRequest { plan_id } -> LspEditApplyResponse {
                                    applied: [path], unchanged: [path] }
POST /v1/lsp/cancel              -> LspCancelRequest { workspace, request_id }  # belt for the shell
POST /v1/lsp/did_change          -> batched document changes (coalesced; 204)

# dap (step 8b)
POST /v1/dap/sessions            -> DapCreateRequest { workspace, adapter: {id, path?},
                                    request: "launch"|"attach", config: Value }
                                    -> DapSession { id, state, adapter, threads? }
GET  /v1/dap/sessions            -> DapSessionsResponse
DELETE /v1/dap/sessions/{id}     -> 202 (disconnect+terminate scheduled)
POST /v1/dap/sessions/{id}/{op}  -> op ∈ breakpoints|threads|stack|scopes|variables|evaluate|
                                    continue|pause|step_over|step_in|step_out|restart

# events (closed EventType enum gains) — SSE ring, same Frame envelope
index.progress, index.ready, index.rebuilt, index.limit
lsp.server_changed, lsp.diagnostics, lsp.progress
dap.stopped, dap.continued, dap.output, dap.exited, dap.terminated, dap.breakpoints_changed
```

**ErrorCode additions** (closed vocabulary, with HTTP status): `index_not_ready` (409), `index_limit`
(409), `search_query_invalid` (422), `lsp_server_not_found` (404), `lsp_server_failed` (502),
`lsp_timeout` (504), `lsp_cancelled` (409), `lsp_edit_stale` (409), `lsp_edit_target_refused` (403),
`lsp_edit_plan_expired` (409), `lsp_capability_missing` (422), `dap_adapter_not_found` (404),
`dap_session_not_found` (404), `dap_request_failed` (502), `dap_launch_refused` (403),
`dap_reverse_request_unsupported` (501). The vocabulary is deliberate: each value is a *distinct
client decision* (retry, show install hint, re-preview, ask for trust), which is the rule step 4/5
already applied.

---

## 7. Testing: protocol doubles, goldens, latency harness, CI

### 7.1 `--fake-lsp` / `--fake-dap` (E92)

Architecture V3 requires them as **real separate processes speaking the real wire**; the step-7 record
already depends on `--fake-lsp` for G7-10. Design:

- **Where**: two binaries in the workspace — `crates/lsp/src/bin/codedon-fake-lsp.rs` (or
  `tools/fake-lsp/`; the crate bin is simpler for `CARGO_BIN_EXE_codedon_fake_lsp` in tests) and the
  same for DAP. They must be workspace members so `cargo test --workspace --locked` builds them and
  `cargo deny` covers them (they are first-party, MIT OR Apache-2.0).
- **Behaviour matrix** (argv or an env-driven script file; each mode is a goldens test):
  `--mode=normal` (initialize + capabilities, hover, completion with a fixed list, signature,
  diagnostics pushed after `didOpen`, rename returning a 3-file `WorkspaceEdit`, formatting),
  `--position-encoding=utf-8` (negotiation + engine-side translation), `--delay-ms=N` (latency
  harness), `--crash-after=initialize` / `--exit-mid-request`, `--no-cancel` (ignore
  `$/cancelRequest`) / `--record-cancels` (report cancels on stderr in a machine-readable line so the
  test asserts cancellation was *sent*), `--garbage=framing|json` (malformed frame / invalid JSON),
  `--oversize` (a 40 MiB frame → engine refuses + kills), `--apply-edit` (server-initiated
  `workspace/applyEdit` → must be answered `applied:false` and must not write), `--slow-diagnostics`
  (version staleness), `--stderr-noise` (log lines that must not be parsed as protocol).
- **DAP fake**: `initialize`/`launch`/`initialized`, breakpoints verification, a `stopped` event with a
  thread/frame/scope/variable tree, `evaluate`, `output`, `exited`/`terminated`;
  `--mode=stdio|tcp` (both transports), `--run-in-terminal` (reverse request → assert refusal),
  `--crash-after=launch`.
- They are **not** in the shipped binary (debug/test only — the engine's command surface stays closed;
  they are separate binaries and never spawned by the product).

### 7.2 Protocol goldens

- Framing goldens (bytes-in/bytes-out): header case, extra headers, `\r\n\r\n` boundary split across
  reads (a 1-byte-at-a-time reader test — the classic framing bug), EOF mid-header, EOF mid-body,
  `Content-Length: 0`, negative/absurd length, two frames in one read, trailing junk after a frame.
- JSON-RPC goldens: request/response/notification envelopes, `id` type round-trip (number and string),
  `$/cancelRequest`, error objects (`code`, `message`, `data` preserved), unknown method →
  `MethodNotFound`, notification with params omitted.
- LSP payload goldens on the engine side: `initialize` params (the capability set is stable and a diff
  is reviewed), `publishDiagnostics` → `lsp.diagnostics` event, `WorkspaceEdit` →
  `LspEditPlan` (the three-file rename fixture).
- DAP payload goldens: `initialize`/`launch` args, `stopped` → `dap.stopped`, variable paging.

### 7.3 Latency harness

- `--fake-lsp --delay-ms=0`: measures the engine half only (target ≤ 1.5 ms p95 per request, §4.7).
- `--fake-lsp --delay-ms=30`: the step-7 G7-10 end-to-end budget (≤ 120 ms p95 keystroke→paint) is run
  by the UI harness; step 8 supplies the engine-side p50/p95 and stores both in the baseline JSON
  (§10 V8).
- Search latency harness: generated 100k-file fixture (the step-8 gate fixture, built once and cached
  in CI) + 20 recorded queries (rare/common/phrase/symbol/path) with p50/p95 stored; a > 20 % nightly
  regression fails (V8).
- All numbers recorded with host, build hash, corpus parameters and percentile method (step-7 §7.4
  discipline).

### 7.4 CI

- `cargo test --workspace --locked` on `windows-2025` **and** `macos-14`, **no `continue-on-error`**
  on either (architecture R1/V5 — the previous repo's macOS gap is a named risk).
- The fake-LSP/DAP suites are *not* `#[ignore]`d; the real-server tests (rust-analyzer / tsserver /
  pyright / gopls / lldb-dap) are `#[ignore]` and run in **one opt-in job** that may fail for
  "not installed" but must report the reason — the step-10 rule for real adapters applied here.
- `cargo deny` with the new crates; the DAG gate table extended; `THIRD_PARTY.md` regenerated (the
  grammar pack is ~20 rows); the workspace `Cargo.lock` diff is reviewed.
- Nightly: the 100k-file search/index budget job (a self-hosted or large-runner job if GitHub's disk
  is too slow — decide at step 8 with a measurement, not now).

---

## 8. The step-8 gate (measurable form)

The architecture's step-8 gate (§14) is the baseline; this is its measurable form. It **keeps the
architecture's four requirements** (code-index goldens; the index walker *is* the step-5 `ignore`
profile; LSP tests with `--fake-lsp` on both mechanisms; completion p95 through the two hops) and makes
each falsifiable. Steps marked **(8b)** belong to the DAP split (E85). All on Windows 11 and
macOS 15+, with numbers recorded under `docs/evidence/step8/`.

| # | gate | threshold / evidence | new/changed |
| --- | --- | --- | --- |
| G8-1 | **Index goldens** | fixture workspace (multi-language, 500 files) → exact `files`/`symbols` rows; per-language symbol fixtures incl. the TypeScript case (must find `function`/`class`/`method`, E79); a changed grammar/query changes the golden only via a reviewed diff | sharpened |
| G8-2 | **One walker** | a test asserts `codedon-index` calls `codedon_core::ignore::walk_entries`/`index_walker` and contains no `WalkBuilder`/`ignore::` construction of its own; the walker profile is `IgnoreProfile::index` with `parents(true)`/`max_filesize` | as architecture |
| G8-3 | **Ignore + secret + binary semantics** | nested `.gitignore`, `.ignore`, `require_git`, hidden, `max_filesize`, `.git`/`.codedon`, `.env`/`id_rsa`/`*.pem`, binary: each is absent from `files`/`body`/`names` and from all three search surfaces; a symlink outside the root is refused by the boundary | new |
| G8-4 | **Incremental correctness** | scripted watcher sequence (create, change same digest, change new digest, rename, delete, `rescan_required` gap) → index rows after each step; a rescan observes external deletions; no duplicate rows; digest-equal change is a no-op (counter) | new |
| G8-5 | **Search latency** | 100k-file fixture: content search p95 ≤ 50 ms (rank+20 snippets), symbol p95 ≤ 30 ms, path candidates ≤ 10 ms, `count(*)`-only ≤ 5 ms; 20 queries stored in the baseline; > 20 % regression fails nightly | new (V8) |
| G8-6 | **Tokenizers** | exact identifier search for `parse_document` returns only exact matches (the measured loose-phrase case is the negative fixture); CJK and emoji identifiers match; a query containing `"`, `*`, `(` cannot error the FTS5 parser (proptest + fuzz corpus) | new |
| G8-7 | **Index build budget** | 100k-file fixture: cold build ≤ 60 s single-threaded, ≤ 20 s with the worker pool; `code.db` ≤ 150 MB; engine RSS during build ≤ +400 MB over idle; cancellation at 50 % commits the batches already written and resumes | new |
| G8-8 | **Disposable index** | delete `code.db` while the engine runs → next search rebuilds (progress events, no error); a DB with an unknown `analyzer_version`/corrupt header is rebuilt, never migrated; a failed build leaves the old index usable (swap via rename) | new |
| G8-9 | **LSP handshake** | `--fake-lsp`: `initialize` capability set golden, `initialized`, position encoding `utf-16` negotiated; `--position-encoding=utf-8` → engine translates and the result positions are identical; unknown encoding → typed refusal | new |
| G8-10 | **LSP request matrix** | fake + golden for hover, completion (incl. `textEdit`/`insertText` range mapping), signature, definition, references, documentSymbol, formatting preview; unknown capability → `lsp_capability_missing`; timeout → `lsp_timeout` with `{method, elapsed_ms}` | new |
| G8-11 | **Diagnostics push** | `publishDiagnostics` → `lsp.diagnostics` SSE with UTF-16 ranges; stale `version` is marked and never applied to newer text; > 1,000 diagnostics truncated with a count; clearing (empty list) removes the document's diagnostics | new |
| G8-12 | **Edit safety matrix** | preview→apply on the fake's 3-file rename: success (digests match), `lsp_edit_stale` (file changed between preview and apply, **no file written**), `lsp_edit_target_refused` (outside root / `.git` / secret), rollback (second write fails → first restored), TTL expiry, double-apply refused, `workspace/applyEdit` answered `applied:false` and nothing written | new |
| G8-13 | **Server supervision** | crash → `failed` + `lsp_server_changed`, no silent restart; restart backoff; idle reap sends `shutdown`/`exit`; **tree-kill**: fake spawns a grandchild (`--spawn-child`), reap kills both on Windows and macOS (assert by pid); pool bounds 5/root + 5 total; a 32 MiB frame and a `Content-Length`-less stream are refused and the server killed | new |
| G8-14 | **Detection matrix** | ≥ 8 registry entries probed on both OSes with the fake installed under a temp PATH; 3 s probe timeout; 60 s cache (second probe is a counter no-op); Windows `.cmd` shim resolution (node script path) and the quoting test; macOS: a Finder-like minimal PATH still finds a server in `/opt/homebrew/bin`; **a server is never started before trust** | new |
| G8-15 | **Two-hop completion p95** | engine-side: request→response p95 ≤ 1.5 ms with a 0-delay fake; end-to-end: step-7's G7-10 ≥ 120 ms budget run with this fake; a new keystroke's request sends `$/cancelRequest` for the previous id (asserted from the fake's stderr) and the engine drops the stale result | as architecture (E5) |
| G8-16 | **Determinism/CI** | fake-LSP suite 20 consecutive runs, zero flakes; `windows-2025` + `macos-14` required, no `continue-on-error`; `cargo deny` + DAG + THIRD_PARTY gates green; the real-server opt-in job reports (not fakes) its transcript | new |
| G8-17 | **DAP (8b)** | fake DAP over stdio **and** TCP: handshake order enforced, breakpoints verified/unverified, `stopped`→`dap.stopped`, stack/scopes/variables paging caps, evaluate, terminate → adapter tree killed (grandchild), `runInTerminal` → typed refusal, crash mid-launch → `dap.terminated` with reason, trust gate refuses an untrusted workspace | new (step 8b) |

**What this gate deliberately does not prove:** that any particular real server behaves (the opt-in job
reports, the fake suite proves the engine); macOS FSEvents-driven index freshness on a real network
volume (step 12/13); DAP's real adapters (8b opt-in); the editor's rendering of results (step 7);
memory ceilings of the webview (step 7/9).

---

## 9. Risks (each with a falsifier)

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R8-1 | **Search ranking is fast enough on a synthetic corpus but not on a real one** (long lines, minified files, huge single files) | medium | medium (search feels slow) | the 100k gate fixture includes a minified-file and long-line bucket; `index_max_filesize` caps pathological files; Tantivy is the documented fallback (E75) with a named trigger | a real workspace where content p95 > 50 ms with a warm index |
| R8-2 | **The FTS5 watcher path misses changes** (debounce + digest race, rename stitching, gap) → stale results presented as fresh | medium | high (wrong answers) | digest-first updates; `rescan_required` → full rescan; every response carries `indexed_at` and the UI can show "indexing"; G8-4 | a search result whose file on disk does not contain the term |
| R8-3 | **A language server executes project code before the user trusted it** (rust-analyzer → `cargo check` → `build.rs`) | medium | critical (RCE) | servers start only for trusted workspaces; explicit first-use consent; scrubbed env; no server spawn from preview/detection probes beyond `--version`; G8-14 | a server process observed for an untrusted workspace |
| R8-4 | **Edit-safety bypass** (a second write path, a stale plan applied, outside-root write) | low | critical (data loss / escape) | one plan/apply path; `workspace/applyEdit` refused; digest re-read under the write lock; rollback; G8-12 | any file write attributable to a language server that did not go through a plan |
| R8-5 | **The first-party framing layer has a protocol bug class we cannot test** (partial reads, id reuse, cancel race) | medium | high (every LSP/DAP feature) | byte-at-a-time framing tests; fakes that misbehave on purpose; request-id monotonicity + pending-map asserts; ~450 lines instead of a dependency | an LSP failure only reproducible against a real server; a cancel that kills the wrong request |
| R8-6 | **FTS5's no-top-k-pruning makes a common-term query slow at 100k+** | medium | medium | two-phase snippets; caps; `total_hits` exact only within cap; a query-time budget with `InterruptHandle`; Tantivy fallback trigger | a common-term search > 50 ms p95 at 100k files |
| R8-7 | **Grammar/query churn silently changes symbols** (a grammar bump renames a node) | high | medium (search quality) | exact pins; per-language symbol goldens; a recorded upgrade with a fixture diff (step-7's grammar policy) | a grammar bump that changes a golden without a reviewed diff |
| R8-8 | **DAP debugging is deferred so long that the "Run and Debug" promise is hollow** | medium | medium (product) | the crate boundary and transport/adapters are decided now; 8b is scheduled with its own gate; the UI shows "debugging not available in this build" honestly rather than a broken surface | a release that claims debugging without G8-17 passing |
| R8-9 | **macOS process/kill/WKWebView behaviours are assumed** (launchd PATH, `task_info` RSS, FSEvents freshness, TCP loopback) | medium | high (half the market) | every platform-sensitive gate runs on `macos-14`; the macOS-specific unknowns are listed in §13 with the step that discharges them | a macOS-only failure in the fake/real suites |
| R8-10 | **The 120 ms completion gate passes with the fake and fails with real servers** | medium | high (the IDE feels slow) | the opt-in real-server job records real p50/p95 (not a fake); step-7's measured two-hop budget; the architecture's cache/prefetch fallback is planned, not improvised | a real rust-analyzer/tsserver completion p95 above the recorded budget |
| R8-11 | **The index's dependency on step 5's walker drifts** (someone adds a second ignore configuration) | medium | medium | G8-2 asserts the call; `IgnoreProfile::index` is the only constructor used | a second `WalkBuilder` in the tree |
| R8-12 | **Grammar pack bloats the binary/build** (20 grammars × `cc`) | medium | medium | measured 8.21 MB for 5 grammars (no LTO); a 20-grammar budget measured at step 8; `codedond` binary budget is a gate number | a build time or binary size over the recorded budget |

---

## 10. What changed since the step-7 record and the architecture (E75–E97)

**E75 — FTS5 is the index engine; Tantivy is the fallback, not the base.** Measured at 20k files /
33.7 MB: FTS5 contentless build 0.68 s, 21 MB, `bm25` top-50 2.4 ms, per-file update 0.027 ms; Tantivy
0.34 s, 21 MB, top-50 **0.05 ms**, per-file update **1.68 ms**. Tantivy wins the query by 30–50× and
loses the incremental path by 40–60×; the product's index is watcher-driven and disposable, so FTS5
wins. Revisit trigger: a ≥1M-file workspace, or content search p95 > 50 ms with a warm FTS5 index.

**E76 — FTS5 ranks by scoring the whole posting list and `snippet()` costs 2–4× the ranking.**
Measured @20k: match-only 0.17 ms, `bm25` top-50 2.4 ms, +`snippet` over 50 5.6–5.8 ms. Search is
therefore two-phase: rank ids, then build snippets for the visible page from a bounded re-read.

**E77 — `unicode61` splits identifiers at `_`; the symbol index needs `tokenchars '_$'` and its own
table.** Measured vocabulary 40,188 → 181,963 terms (4.5×; 6× at 5k files) and one term's hits 24 →
2 (loose phrase → exact). Content keeps `unicode61`; symbols preserve identifiers.

**E78 — tree-sitter parse is cheap, query compilation is not.** Single-thread incl. tags: Rust
2,961 files/s, Python 1,913, Go 2,699, C++ 2,578, TypeScript 1,147; p95 parse 0.27–0.97 ms. Compiling
the tag query per file measured 32 files/s on C++ vs 2,578 compiled once; per-language compile 1.9 ms
(Go) to 30.2 ms (C++).

**E79 — the grammar crates' shipped `tags.scm` are uneven and cannot be shipped unmodified.**
`tree-sitter-typescript 0.23.2` yields **0 definitions** over 600 TS files (its query has
`function_signature` but not `function_declaration`/`class_declaration`/`method_definition`); Rust,
Python, Go, C++ yield ~15/file. Grammar crates do not expose query text as Rust data, so the query pack
is first-party (MIT files, vendored, per-language goldens) with a per-language regex fallback.

**E80 — `tree-sitter 0.27.2` replaces §4.2/§12.1's `0.25.x`.** `TREE_SITTER_LANGUAGE_VERSION 15`,
`MIN_COMPATIBLE_LANGUAGE_VERSION 13`; grammars are ABI 14–15 (Rust 15, TypeScript 14) and depend only
on `tree-sitter-language 0.1`; MSRV 1.90 ≤ 1.98; default features are `std` only (never `wasm`).

**E81 — `async-lsp` cannot cancel outbound requests and pins `lsp-types 0.95`, so the LSP plumbing is
first-party.** `ClientSocket::request` hides the request id assigned by the main loop (verified source);
the crate implements only incoming cancellation. The first-party JSON-RPC layer (~450 lines) is shared
with DAP, gives explicit ids/cancellation/timeouts/frame caps, and keeps `lsp-types 0.97` as the payload
types. Falsifier: the layer grows past ~600 lines or the fakes expose a framing bug class → take
`async-lsp` and accept no cancellation.

**E82 — `lsp-types 0.97` is stale (2024-06) but dominant (14.2M recent downloads); `gen-lsp-types
0.11` (MIT, 2026-07, generated from the official metamodel, used by `tower-lsp-server` 0.24-rc.1) is
the watch-list replacement.** `Uri` is `fluent_uri`; the file↔URI conversion is owned by
`codedon-lsp` (mapping through the model's `FileUri`), so the ergonomics issue does not leak.

**E83 — process-tree kill needs no `unsafe` and no `codedon-platform` crate at step 8.**
Windows: `win32job 2.1.0` Job Object (`limit_kill_on_job_close` + `assign_process(child.raw_handle())`).
Unix: `Command::process_group(0)` + `rustix 1.1.6::process::kill_process_group` (MIT arm of its SPDX).
`kill_on_drop` alone leaves grandchildren (what every language server spawns). The step-5 record's
`codedon-platform` plan stays for the job runner; it is not a step-8 dependency.

**E84 — no DAP crate is usable; the client is first-party, and the adapters do not share a transport.**
`dap` dead since 2024-02; `emmy_dap_types 0.2.0` is a 3-star types-only fork on DAP 1.62; `dapts`
types-only 0.0.x; `dscode-dap 0.1.0` one release old. lldb-dap/debugpy/dlv speak stdio, codelldb
speaks TCP, so the client needs both (one framing layer).

**E85 — DAP is split out of step 8: step 8 = index + LSP (+ the shared framing); DAP = step 8b.**
§14 places DAP in Phase 2 while §3.1/§3.3 list the crate; combining the checkpointed debugger client
with the index would make step 8's gate unmeasurable and delay the editor's real LSP.

**E86 — `codedon-index` is a pure/IO split, not a monolith.** Per §3.2 rule 5 / V1, `query`, `schema`,
and the symbol-mapping half are pure (no fs/clock/DB); the walker/parser/store/indexer are IO modules
behind them. This is what makes the index goldens and the TypeScript-query bug unit tests.

**E87 — the index stores no file content: FTS5 `content=''` + `contentless_delete=1`, `detail=full`
for body.** Measured: contentless 21 MB vs stored 69 MB @20k files (3.3×), 0.027 vs 0.040 ms/file
updates; `detail=none` is 5 MB but refuses phrase queries (measured error), so only the symbol table is
a candidate for `detail=none`. Snippets come from a bounded re-read of the visible page.

**E88 — the file list is a first-class index output, and quick-open ranking stays in TypeScript.**
`files` serves quick open and joins search; the trigram path index measured 6.8× the path text but only
4 MB @20k paths and 0.06 ms. `nucleo`/`nucleo-matcher` are **banned by `deny.toml`** (MPL-2.0), which
is why the engine returns candidates and the view-model ranks — a consequence of the licence policy
that §12.2 already assumed.

**E89 — LSP detection is a per-OS problem, not a PATH lookup.** Windows: PATHEXT plus npm `.cmd` shims
(which must be resolved to `node <script>` or run through `cmd.exe /C` with a quoting test); macOS:
a Finder-launched app inherits launchd's minimal PATH, so `/opt/homebrew/bin`, `/usr/local/bin`,
`~/.cargo/bin`, `~/.local/bin` must be probed explicitly. Probes are argv-only, 3 s, 60 s cache.

**E90 — starting a language server executes project code; the trust gate is a security control, not a
UX nicety.** rust-analyzer runs `cargo check` (build scripts), gopls runs `go list`; servers therefore
start only for trusted workspaces, with a scrubbed environment (no engine token) and a 32 MiB frame
cap so a malicious server cannot OOM the engine.

**E91 — the step-8 wire additions are contract revision 5.** Step 7's revision 4 (documents) is in the
working tree; step 8 adds index/search/LSP/DAP routes, six event types and sixteen error codes (§6.3).
Revision 4 must be committed/blessed before step 8's revision 5 is blessed.

**E92 — the protocol doubles are the test strategy, and they are first-class binaries.** `--fake-lsp`
and `--fake-dap` are workspace members (so `cargo test --workspace --locked` and `cargo deny` cover
them), speak the real wire over real pipes, and have a misbehaviour matrix (garbage, oversize, crash,
no-cancel, slow, run-in-terminal) — the only way the framing layer, the cancellation path and the
120 ms budget are testable in CI. Step 7's G7-10 cannot pass without the LSP fake.

**E93 — servers and adapters are detected, never bundled; their licences never enter the Rust graph but
are recorded.** rust-analyzer (nightly, Apache-2.0/MIT), typescript-language-server 6.1.0
(Apache-2.0), pyright 1.1.414 (MIT), gopls v0.24.0 (BSD-3-Clause), clangd (LLVM 23.1.7, Apache-2.0
WITH LLVM-exception), jdtls (EPL-2.0) — the last two are licence families the *product* does not ship,
so they stay out of `Cargo.lock` and `deny.toml` while the registry metadata names them.

**E94 — search caps and cancellation are protocol, not UI conventions.** Every response carries
`truncated` + `total_hits`; cancellation is an HTTP request drop → `CancellationToken` → FTS5
`InterruptHandle`, plus `$/cancelRequest` for LSP-backed work. No silent truncation, no whole-file scan
on the keystroke path.

**E95 — the 100k-file gate numbers are set from measured throughput and stated as extrapolations.**
Parse+tags ≈ 35–50 s single-thread / 9–13 s at 4 workers (extrapolated), FTS5 insert 2.5–4.5 s,
contentless `code.db` ≈ 105 MB, content search p95 12–18 ms → gate **50 ms**, build gate **60 s /
20 s**, both stored in the V8 baseline.

**E96 — debugging is arbitrary code execution and is trust-gated per session.** `launch` needs a
trusted workspace, an explicit user action, a scrubbed environment and a bounded adapter log; `attach`
requires a typed pid; `runInTerminal`/`startDebugging` are refused with a typed error until terminal and
child-session support exist.

**E97 — step 7 and step 8 interlock and the hand-off must be stated.** G7-10 needs step 8's
`--fake-lsp`; step 8's preview/apply needs step 7's `codedon-document` position mapping and its
`lsp_cancel`/document-version contract. Either step can be *demonstrated* alone, neither can *pass* its
gate alone; the scaffold order should commit step 7 before starting step 8's gate runs.

---

## 11. Proposed edits to the governing documents (proposed, **not applied**)

`../rebuild-core-architecture.md`:

- **§4.1 E2 (highlighting/parsing):** replace "`tree-sitter` (MIT) and a grammar pack, or a per-language
  regex/heuristic fallback" with the measured version: tree-sitter **0.27.2**, a **20-grammar** pack
  with ABI assertions, **first-party tag queries** (the grammar crates' own are uneven — E79), and the
  per-language fallback; add "the index stores no content" (E87) and the grammar-pack binary cost.
- **§4.1 E5 (LSP in the engine):** replace "`async-lsp 0.2.4` + `lsp-types 0.97`" with "**`lsp-types
  0.97` payloads + a first-party `Content-Length` JSON-RPC layer shared with DAP** (E81; `async-lsp`
  rejected because it cannot cancel outbound requests and pins `lsp-types 0.95`)"; add the
  server-initiated `workspace/applyEdit` refusal; add the 32 MiB frame cap, the 5/30 s deadlines, and
  the trust precondition for starting a server (E90).
- **§4.1 E6 (DAP):** add the transport split (stdio + TCP), the adapters' measured versions/licences,
  and the reverse-request refusal until step 9.
- **§3.1/§3.2 (crate graph):** add `codedon-index → {model, core}`, `codedon-lsp → {model, core,
  document}`, `codedon-dap → {model, core, document}`, and `codedond →` the three; state that the
  index's **query/schema/symbol-mapping** half is pure (§3.2 rule 5) — E86.
- **§8.1/§8.2:** record `index/code.db`'s pragmas/lifecycle (rebuild-not-migrate, `analyzer_version`)
  and that it is **contentless** (E87).
- **§10 V8:** add the step-8 budgets (100k index build, search p95, engine-side LSP request p95) to the
  stored-baseline list.
- **§12.1 (dependency table):** update `tree-sitter` to `=0.27.2`, the grammar rows to the pack with
  two Apache-2.0 exceptions (`tree-sitter-elixir`, `tree-sitter-jinja` if taken), add `lsp-types
  =0.97.0`, `which =8.0.6`, `win32job =2.1.0`, `rustix =1.1.6`; **remove** `async-lsp`; note
  `nucleo`/`nucleo-matcher` remain banned (already in `deny.toml`).
- **§14 (steps):** insert **step 8b — `codedon-dap`** after step 8 with §8's G8-17; restate step 8's
  gate as G8-1…G8-16 of this record; note the step-7/step-8 interlock (E97).

`../DECISIONS.md`: record the component decision (step-8 research) with the adopted deviations:
no `async-lsp`, tree-sitter 0.27.2 + first-party query pack, contentless FTS5 index, DAP split (E81,
E80, E87, E85), and the `deny.toml` confirmations (no change needed: `nucleo` already banned; the four
new crates are allow-listed as-is).

`step-7-editor-stack.md`: a historical record; its §13 item 6 ("real servers' position encoding") and
its `--fake-lsp` dependency are discharged here (E97) rather than edited into it.

---

## 12. Sources

Registry and package facts (fetched **2026-12-02**):

- crates.io `/api/v1/crates/<name>` for `tree-sitter` (+ 0.27.2 features and dependencies, MSRV 1.90),
  `tree-sitter-language`, the 20+ grammar crates, `async-lsp` 0.2.4 (+ its `Cargo.toml` `lsp-types
  0.95` pin and dependency list), `lsp-types` 0.95.0/0.97.0, `lsp-server` 0.10.0, `tower-lsp` 0.20.0,
  `tower-lsp-server` 0.24.0-rc.1, `gen-lsp-types` 0.11.0, `emmy_lsp_types`, `dap`, `emmy_dap_types`
  0.2.0, `dapts` 0.0.6, `dscode-dap` 0.1.0, `substrate-framing` (AGPL — excluded), `tantivy` 0.27.0,
  `rusqlite` 0.43.0, `which` 8.0.6, `win32job` 2.1.0, `rustix` 1.1.6, `process_control` 5.2.0,
  `command-group` 5.0.1, plus download counts/MSRV/edition.
- npm registry `/latest`: `typescript-language-server` 6.1.0 (Apache-2.0), `pyright` 1.1.414 (MIT),
  `vscode-langservers-extracted` 4.10.0 (MIT), `yaml-language-server` 2.0.0 (MIT),
  `bash-language-server` 5.8.1 (MIT), `vscode-json-languageserver` 1.3.4 (MIT).
- PyPI: `debugpy` 1.8.22 (MIT, `requires_python >=3.10`), `pyright` 1.1.414 (MIT).
- Go module proxy: `gopls v0.24.0` (2026-10-14).
- GitHub: `rust-lang/rust-analyzer` (nightly, 17,035 stars, Apache-2.0),
  `go-delve/delve` v1.27.2 (2026-09-09, MIT), `vadimcn/codelldb` v1.12.3 (2026-08-23, MIT),
  `llvm/llvm-project` llvmorg-23.1.7 (2026-12-02), `sztomi/dap-rs` (last commit 2024-02-16),
  `EmmyLuaLs/emmy_dap_types` (0.2.0, 3 stars), `oxalica/async-lsp` (releases, commits),
  `gluon-lang/lsp-types` (last release 0.97.0, 2024-06-04), `ribru17/gen-lsp-types` (0.11.0,
  2026-07-28, pushed 2026-11-30).
- `https://static.crates.io/crates/...` tarballs read directly: `lsp-types` 0.95.0 and 0.97.0
  (`uri.rs`, `lib.rs`, `notification.rs`, `request.rs`), `async-lsp` 0.2.4 (`src/lib.rs`,
  `src/concurrency.rs`, `src/router.rs`, `src/stdio.rs`, `src/omni_trait_generated.rs`,
  `examples/client_trait.rs`), `tree-sitter` 0.27.2 (`include/tree_sitter/api.h`,
  `binding_rust/lib.rs`), `tree-sitter-rust` 0.24.2 / `tree-sitter-typescript` 0.23.2 /
  `tree-sitter-python` 0.25.0 / `tree-sitter-go` 0.25.0 / `tree-sitter-cpp` 0.23.4 /
  `tree-sitter-javascript` 0.25.0 / `tree-sitter-c` 0.24.2 / `tree-sitter-java` 0.23.5 (Cargo.toml,
  `bindings/rust/lib.rs`, `src/parser.c`, `queries/tags.scm`), `lsp-server` 0.10.0 (`lib.rs`,
  `msg.rs`, `req_queue.rs`, `stdio.rs`), `emmy_dap_types` 0.2.0 (`requests.rs`, `base_message.rs`,
  `server.rs`, `utils.rs`), `dscode-dap` 0.1.0, `tantivy` 0.27.0
  (`src/collector/top_score_collector.rs`, `src/core/searcher.rs`), `win32job` 2.1.0 (`job.rs`,
  `limits.rs`, `query.rs`), `which` 8.0.6 (`finder.rs`, `lib.rs`), `gen-lsp-types` 0.11.0
  (`src/json_rpc.rs`, `src/lib.rs`).
- `tokio` 1.54.1 source from the local cargo registry (`src/process/mod.rs`:
  `process_group`, `creation_flags`, `kill_on_drop`).
- docs.rs: `rustix::process::kill_process_group`, `process_control`, `tantivy::collector::TopDocs`
  (`.order_by_score()` required in 0.27).
- SQLite FTS5 documentation (tokenizers `unicode61`/`trigram`, `prefix=`, `detail=`, `content=''`,
  `contentless_delete`, `bm25()`, `snippet()`), SQLite 3.43 release notes (contentless_delete).

Primary documentation:

- Debug Adapter Protocol spec + `debugAdapterProtocol.json` (192 definitions), microsoft/debug-adapter-protocol.
- Language Server Protocol 3.17 (`$/cancelRequest`, `workspace/applyEdit`, `general.positionEncodings`).
- LLVM `lldb-dap` README (DAP over stdio; launch/attach configuration).
- debugpy repository (`src/debugpy/adapter/__main__.py`) and README (DAP implementation).
- CodeLLDB MANUAL (launch configuration, stdio redirection) — the adapter *transport flag* is the one
  unverified item (§13 #6).

Repository files read:

- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `tools/check_dag.py`,
  `crates/core/src/{ignore.rs,watch.rs,event.rs,lib.rs}`, `crates/model/src/event.rs`,
  `crates/api/src/{routes.rs,error.rs}`, `crates/engine/tests/support/mod.rs`,
  `contract/v1/{VERSION,CHANGELOG.md,golden/Routes.json}`, `docs/DECISIONS.md`,
  `docs/research/step-{3,4,5,6,7}-*.md`.

**Measurements on this machine** (scratch harness, not in the repository):
`C:\Users\dwell\AppData\Local\Temp\codedon-step8-bench\` — `fts5bench <files> <lines>`,
`tsbench <files> <lines> <queries-dir>`, `tantivybench <files> <lines>`, built with
`rustup run 1.99.1 cargo build --release`; host Windows 11 10.0.26200, i9-12900KF (16C/24T), 64 GB;
corpus seed `0x51ED2701`; commands and full outputs quoted in §3.7/§3.4.

---

## 13. Unverified and open items (each names the step that discharges it)

| # | item | why it is open | discharged by |
| --- | --- | --- | --- |
| 1 | 100k-file index build / search / memory on a real workspace | only 20k synthetic files measured; 100k numbers are linear extrapolations | step 8, G8-5/G8-7 |
| 2 | 4-worker parse throughput (the 9–13 s extrapolation) and RSS ceiling during a build | single-thread and no RSS measured | step 8, G8-7 |
| 3 | Real servers' position-encoding behaviour (utf-16 chosen vs utf-8 insisted) and the translation cost | fake only; step-7 §13 #6 asked for it | step 8, G8-9 + the opt-in job |
| 4 | Completion p95 with a real rust-analyzer/tsserver/pyright/gopls through the two hops | no servers run in this session | step 8 opt-in job (reported, allowed to fail for "not installed") |
| 5 | Whether `detail=none` is acceptable for the symbol table (no phrase search over names) | measured size/latency, not the product need | step 8, G8-5/G8-6 |
| 6 | **codelldb's exact CLI transport** (`--port`/`--stdio`) | the repo README/MANUAL do not document the raw adapter CLI; needs the installed adapter | step 8b, G8-17 |
| 7 | macOS specifics: Finder-launched PATH probe list, `task_info` RSS sampling, FSEvents freshness under the index, loopback TCP for DAP | no Mac in this session | step 8/8b macOS CI jobs, R8-9 |
| 8 | Windows Job Object assignment race (a grandchild spawned between `spawn` and `assign_process`) | cannot be closed without `CREATE_SUSPENDED` support in `tokio::process`; the window is ~µs and the server has not been told to initialize | step 8, G8-13 (a stress test) |
| 9 | `lsp-types 0.97` ↔ `codedon-model::FileUri` conversion for Windows UNC/drive-case and macOS normalisation | design; the model's `FileUri` is already canonical, but the round-trip fixtures do not exist yet | step 8, G8-9 (+ a proptest over the model's path corpus) |
| 10 | Grammar pack final list and ABI assertion values for all 20 crates | 8 grammars' `parser.c` ABI read (Rust 15, TS 14); the rest assumed ≥ 13 | step 8, G8-1 (a build-time assert per grammar) |
| 11 | Whether `client/registerCapability` dynamic registrations can be safely ignored for the advertised set | spec-reading, not observed against a real server | step 8 opt-in job |
| 12 | FTS5 `InterruptHandle` behaviour with the bundled `rusqlite` 0.43 (cancellation latency) | API exists; not measured | step 8, G8-5 (cancellation case) |
| 13 | Whether the nightly 100k budget job fits GitHub-hosted runners (disk/CPU) | not measured; may need a self-hosted runner | step 8 decision with a recorded job duration |
| 14 | DAP spec version to implement (the official schema is current; `emmy_dap_types` is 1.62) | first-party types choose their own snapshot | step 8b, G8-17 |
