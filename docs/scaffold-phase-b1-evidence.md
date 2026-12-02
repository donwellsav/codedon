# Phase B1 evidence — the library consumer, `/v1/library`, records, the report and MCP library tools

*2026-12-02. Phase B1 of [`PARITY.md`](PARITY.md). Scope: `codedon-library` (a read-only consumer of
the old product's generated data), contract revision 8 and its 18 routes, the Library/Record UI and
its captures, the Typst report and its artifacts, the `library_*` MCP tools, and the gates that
decide whether this phase is real. Governing decisions:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §1 rule 1, §3.5 W4, §6.7, §8, §12
and [`research/b1-library-stack.md`](research/b1-library-stack.md).*

**What B1 is.** The old product was a workspace over a 322-entry scrap library. B1 makes the
rebuild a *consumer* of that library's generated data, with no import and no migration: the old
files are the data contract. The old app remains the product; the new one is the rebuild, and this
document records exactly what B1 re-landed, what it measured, and what it deliberately did not land.

---

## 0. The result in one page

| gate | result |
| --- | --- |
| **G1 read parity** | 322 entries (204 crates / 115 parts / 3 docs), **4,518** payload files / 76,108,953 bytes, **316/6** licence split, 29 source repos, **174** claims, 29 attribution rows, 204 format rows, 6 bundles, **4,518 hashes re-hashed with 0 problems** and **638 licence-evidence files re-hashed with 0 problems**; catalog digest `3862b625…dad0c` |
| **G2 semantic replay** | **1,575 ranked rows** across 252 page requests and **322 record projections** equal the old engine's own Python ranker/projection; the committed fixture is the old code's output (`tools/b1_reference_dump.py`) |
| **G3 performance** | open (validate + digest + parse) **197 ms**; search avg **1.18 ms** (empty query 0.29 ms); all 322 records **47 ms**; 10 context packs **642 ms**; verify **44.9 s cold / 2.1 s warm** for 4,518 files; report render **8.2 s** (debug) |
| **G4 report coverage + reproducibility** | all 322 ids exactly once, 174 claims, 29 attributions, 316/6 licences, six NOASSERTION notes verbatim; PDF **23 pages / 1,382,036 B**; PDF, HTML and Markdown **byte-identical across two fresh processes** |
| **G5 UI parity/a11y** | **18/18** library+record Playwright tests in **Chromium and WebKit**, **zero axe violations** (wcag2a/2aa/21a/21aa); full UI suite **52 passed, 2 skipped**; **164 Vitest** unit tests including 21 library view-model tests |
| **G6 MCP surface** | **32 tools / 7 resources / 7 templates**, digest-pinned; 11 `library_*` tools are thin `/v1/library` calls; deferred tools are refused with the owning phase named |
| gates | `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check` (advisories/bans/licenses/sources), DAG gate (13 crates), licence gate, THIRD_PARTY drift — all green on this Windows host |

---

## 1. The boundary (why this is a consumer and not a layer)

Architecture §1 rule 1 says the core has no catalogue/library concept, and §3.5 W4 says the library
is a consumer, not a layer. B1 enforces that structurally:

- `crates/library` (`codedon-library`) depends on **no other workspace crate** — not the vocabulary,
  not the wire contract, not core. The DAG gate has the explicit rule
  (`tools/check_dag.py`: `"codedon-library": frozenset()`).
- Only `codedond` links it, through the **`library` feature** (default on for the product build;
  `--no-default-features` builds a core-only engine without the route module).
- `codedon-mcp` never links the library crate: its `library_*` tools call `/v1/library` like any
  other client. `codedon-api` owns the wire types; no library type enters `codedon-model`.
- `codedon-api`, `codedon-core`, `codedon-storage`, `codedon-index` and `codedon-lsp` do not depend
  on it. The DAG output is 13 crates with every edge downward.

The read-only claim is also structural: `crates/library` opens the root with `std::fs::read` only;
the two write paths (`copy`, `licence_bundle`) take an explicit target and never touch the root. A
test snapshots every file under a fixture root (path → SHA-256) before and after a full read
exercise (all records, all contexts, report render, verify) and asserts the map is unchanged.

---

## 2. The data reader: allow-list, validation, digest

The old checkout on this host is **136 GiB** (77 GiB `engine/target`, 47 GiB `desktop/target`), so
no code path walks it. Everything B1 reads is an explicit allow-list:

```text
manifest.json                       catalog/catalog.json        catalog/buildability.json
catalog/quality.json                catalog/format-gaps.json    catalog/formats.md
catalog/usage.json                  catalog/examples.json       catalog/api.json
catalog/api-signatures.json         docs/claims.md              docs/frictions.md
ATTRIBUTION.md                      NOTICE                      bundles/*.json (one level)
```

plus per-record files reached from a catalog entry (`SCRAP.md`, payload files) and the optional
pinned source clones for licence-evidence re-hashes (`manifest.source_root` → `../repos`; 65 clones
present here). `CODEDON_LIBRARY_ROOT` is the only configuration input; a shipped build never
guesses `../scraplibrary`, and the unconfigured state is an honest empty state, not fixture data.

**Path portability.** All **4,518** catalog payload paths are Windows backslash strings. On macOS a
backslash is a legal filename character, so `crates/library/src/paths.rs` is the only place that
turns a recorded path into components: `\` → `/`, refuse absolute paths, drive/UNC prefixes, NUL
and `..`; joins are confined to their base. `Entry`/`PayloadFile` keep the recorded value.

**Validation at open** (fails closed with a typed code): manifest/catalog identity and version;
`stats.scraps` vs entries; per-kind and total file/byte sums; unique id shape
(`^[a-z0-9][a-z0-9._-]{0,79}$`); kind and category; scrap directory exists; every payload path
normalizes under `payload/` and stays inside its scrap; `file_count` equals the file records;
every entry records a licence; `NOASSERTION` requires its verbatim note; a permissive claim needs
SHA-256/SPDX evidence and its atoms must be a subset of the evidence's atoms; every evidence path
is a LICENCE/COPYING-style file; the claims table parses; attribution rows agree with the catalog
(29 rows, scrap counts, six notes); bundles parse.

**The digest.** `catalog_digest` is SHA-256 over the sorted allow-listed files plus the sorted
`bundles/*.json` (`relpath\0len\0bytes`; absent optional files are recorded as absent). It is
recomputed by `GET /v1/library/status`; a changed tree returns `library_drifted` with both digests,
never a silently stale model. Current value: `3862b625f7cf85866b4f15151305f9abb10b4ae71f84edebe75cd948b02dad0c`.

**Search.** The old substring+IDF ranker is ported exactly (`rank.rs`): terms are `[a-z0-9]+` runs
minus 49 stopwords; `idf = 1 + n/(1+df)`; weights id 3.0, tags 2.0, title 1.6, summary 0.7, notes
0.3, category 0.5; ties break on id; an empty query ranks highlights first (all scores 0). Facets and
counts are computed over the **filtered** set, exactly as the old route did. No FTS5 in B1: the
measured 322-entry ranking is sub-millisecond, and FTS5 would change substring answers (research
§5.1/§5.2). A contentless `library.db` remains a specified, reversible option, not built.

---

## 3. `/v1/library` — contract revision 8

**18 new routes** (contract revision 8; 89 route templates total, was 71):

| | route | notes |
| --- | --- | --- |
| read | `GET /v1/library/status` | configured root, digest, counts, licence split, last verify, report |
| read | `GET /v1/library/entries` | old ranker + facets + server-side sort over the whole filtered set |
| read | `GET /v1/library/entries/{id}` | record: entry, build, licence evidence, risk, limitations, payload digest |
| read | `GET /v1/library/entries/{id}/file` | one confined payload text file (≤256 KiB; binary/secret refused) |
| read | `GET /v1/library/entries/{id}/context` | paste-ready context pack (budget 512–65,536 B) |
| read | `GET /v1/library/evidence` | batch reuse evidence (≤24 ids) |
| read | `GET /v1/library/plan` | need → ranked candidates + nearest starter bundle + warnings |
| read | `GET /v1/library/bundles` | 6 starter bundles, picks resolved |
| read | `GET /v1/library/formats` | 204-row capability matrix |
| read | `GET /v1/library/claims` | 174-row ledger + re-checked subset |
| read | `GET /v1/library/attribution` | 29 repository rows, NOASSERTION notes, licence texts |
| read | `GET /v1/library/report` | report metadata (digest, sections, page count, Typst version) |
| read | `GET /v1/library/report.pdf` | deterministic PDF (`ETag` = report digest) |
| read | `GET /v1/library/report.html` | self-contained HTML (same model) |
| read | `GET /v1/library/report.md` | Markdown (same model) |
| write | `POST /v1/library/entries/{id}/copy` | licence-gated payload copy into a trusted workspace |
| write | `POST /v1/library/licence-bundle` | deterministic stored-ZIP licence bundle |
| action | `POST /v1/library/verify` | explicit re-hash; one run at a time; cached by digest |

**14 error codes** were added (all fail closed and map to one status):
`library_not_configured` 503, `library_unsupported` 422, `library_unreadable` 500,
`library_drifted` 409, `unknown_scrap` 404, `invalid_scrap_id` 422, `secret_file` 403,
`binary_file` 415, `too_many_ids` 422, `licence_not_permitted` 403,
`target_outside_workspace` 403, `library_tool_not_in_build` 501, `verify_in_progress` 409,
`report_pdf_unavailable` 501.

**Semantic deltas, recorded rather than discovered later:**

1. The old route answered `{ok:true,…}`; every `/v1` route uses the one envelope (typed body;
   `{ok:false, code, message, details?}` on failure).
2. `GET /entries` sorts the **whole filtered set** server-side
   (`sort=relevance|title|id|kind|status`) rather than sorting the returned page after clamping —
   the old page-local sort could make later pages unreachable when the requested limit exceeded
   the cap (research §5.4). Paging is derived from `returned`, not the requested limit.
3. The report is generated, not the old 194-page hand-authored book. Page count is explicitly not
   a gate; content coverage is.
4. The context pack ports the old **structure, quotas, trim ladder and byte accounting**, but not
   the old 2,145-line extraction of call-site/API snippets; it reads the same generated files and
   is documented as *structure parity, simplified extraction*.
5. `library_plan` is served by the engine as a projection of catalog search + bundles. The old
   product had no such route; it is a B1 affordance for agents, and it states that no model ran.

Contract mechanics: 237 golden cases; `VERSION` schema revision 8 with
`schema_digest=fnv1a128:767bbe5631d61cb1292dc73d944297f2`; `CHANGELOG.md` has the revision-8
section; the goldens, manifest, `VERSION` and `SCHEMA_REVISION` are checked against each other by
`crates/api/tests/contract.rs` (8 tests green, bless test ignored).

---

## 4. The UI: Library and Record

**Library view** (`apps/codedon/src/components/library/LibraryView.tsx`): a virtualized table
(`@tanstack/react-virtual`, 30 px rows, 322 rows without rendering them all) with the old columns
(entry/title, id, licence, build, size) plus the compare checkbox; a filter sidebar with the three
old facet groups — **Kind**, **Status** (the old capture's label for build), **Category** — each a
counted toggle; a search field (`/` focuses it), the server-side sort cycle, a pager derived from
the observed page size, and a compare tray (≤3) showing the six documented fields (licence, build,
size, closure, evidence, category).

**Record view** (`RecordView.tsx`): title/summary/tags; the identity table (id, kind, category,
language, files, lines, tests, licence, build, entry, source); action bar (`Open example`, `Copy
context pack`, `Evidence inspector`, `Star`, and `Use in project` **disabled** with the reason that
scaffold/vend needs phase B1b/B5); the provenance card including the payload manifest SHA-256 and
the honest "not re-checked by this app" line; React Aria `Tabs` for **Details / Evidence / Context**.
Evidence shows the reuse-risk band, mined limitations, frictions and the licence-evidence files;
Context renders the pack and its `trimmed[]`/`truncated` facts.

**Parity captures.** The two old captures (`ide-library`, `ide-record`) are asserted as behaviour,
not pixel copies:

| old capture surface | new assertion |
| --- | --- |
| library: sidebar kinds/status/category with counts | three facet groups + counted toggles, `aria-pressed` round trip |
| library: result count, table, rows | `1–2 of 322`, columns, id/licence/build/size text; aria snapshot of the table header row |
| library: search + facets + sort | `/` focus, facet filters, sort cycle; the engine calls carry the query/sort/filter |
| library: compare tray | two selections, six fields, 3-max policy |
| record: identity/actions/provenance | 11 identity labels, disabled B1b action + reason, payload SHA-256, honesty line |
| record: details/evidence/context | three tabs; risk/limitations/evidence content; context copy calls `clipboard_write_text` |
| both: empty/unavailable | unconfigured root shows the honest empty state, no table, no fake rows |

The Playwright suite runs the **production Vite build** in Chromium (WebView2 proxy) and WebKit
(WKWebView proxy): 18 library/record tests (9 per project) pass in both, with zero axe violations
at wcag2a/2aa/21a/21aa. The full UI suite is 52 passed / 2 skipped (the two skipped are pre-existing
opt-in tests). No fixture is imported by the app bundle: the bridge seeds the command layer.

*Honest limit:* a Playwright proxy is not the OS webview. Public
[`docs/evidence/b1-library-captures.md`](evidence/b1-library-captures.md) records the mapping and
the `wdio`-based real-webview capture remains a release-phase item (§10).

---

## 5. The report

**One typed model, three renderers.** `ReportModel` is a typed block AST (headings, paragraphs,
tables, bullets, notes) built from the library: counts, build status, the full catalog table (322
rows, sorted by id), licences with the six NOASSERTION notes, attribution (29 rows + licence
texts), the claims ledger (174 rows with the re-checked subset marked), the format matrix (204
rows), bundles, provenance (catalog digest, pinned Typst version, pinned font families, 29 pinned
source commits) and an explicit "what this is not". The same model renders to:

- **PDF** — embedded **Typst 0.15.1** (`typst` + `typst-pdf` + `typst-layout` + `typst-assets`), no
  browser, no Python, no child process. The world serves exactly one in-memory source; the other
  file requests return `NotFound`. The timestamp is `SOURCE_DATE_EPOCH` when set, else the
  catalog's `generated_at`; fonts are the bundled pinned set.
- **HTML** — self-contained, inline CSS, no scripts, no external fonts.
- **Markdown** — for copy/paste and the MCP surface.

**Measured** (Windows host, debug build): 23 pages, 1,382,036 bytes, 8.2 s render; model digest
`8da1b2f8…53b8`; Typst source 140,428 chars. Artifacts are committed under
[`docs/report/`](report/): `report.pdf`, `report.html`, `report.md`, `report.typ`,
`report.manifest.json` (the coverage facts). Generated by
`cargo run -q -p codedon-library --features pdf --example gen_report -- --root ../scraplibrary
--out docs/report`.

**Reproducibility.** Two fresh processes produced byte-identical artifacts:

| artifact | SHA-256 (both runs) |
| --- | --- |
| `report.pdf` | `96fb99f57966ef5ab7d45f434d36f0dbaaef24436d36771bebcdb252bb5cafd9` |
| `report.html` | `002bb9655bd9ab547943b65077587a83b93f910c16195ab286d1e96286ae4241` |
| `report.md` | `0e809dc4d68cab6cd2f77d484fe276faf57d0b0b0f52464d9b5b837582c4bad7` |

The in-process test (`crates/library/tests/report_real.rs`) re-renders and compares PDF/HTML/MD,
parses the PDF with **lopdf** (MIT; never AGPL PyMuPDF), checks the page count, `/Producer`
("Typst"), the embedded font set (pinned faces only; a host-font denylist) and extracted text
(headings + sampled ids + `NOASSERTION`). Coverage assertions: 322 unique ids, 174 claims, 29
attributions, 316/6 licences, and each of the six NOASSERTION notes verbatim in the Markdown.

**Fonts are the licence decision, and it is written down.** `typst-assets` is Apache-2.0 at crate
level but ships Libertinus Serif (OFL-1.1), New Computer Modern (GUST + LPPL sources) and DejaVu
Sans Mono (Bitstream/DejaVu). The crate's own `NOTICE` (which contains the complete OFL/GUST/
Bitstream texts) and `LICENSE` are committed verbatim in `LICENSES/typst-assets-NOTICE.txt` and
`LICENSES/typst-assets-LICENSE.txt`; `deny.toml`, `LICENSES/README.md` and `THIRD_PARTY.md` record
the exception. The fonts are **not** added to the general allow-list.

**Advisory boundary.** Typst 0.15.1's `citationberg` pins `quick-xml` 0.38.x
(RUSTSEC-2026-0194/0195, `untrusted XML`). `codedon-library` compiles one in-memory Typst source,
never uses CSL/bibliography and never parses attacker XML; both ids are ignored **with that reason**
in `deny.toml`, and nothing else is ignored. `ar_archive_writer` (build-only,
Apache-2.0 WITH LLVM-exception) has a per-crate written exception.

---

## 6. The MCP library tools

`codedon-mcp` now declares **32 tools, 7 resources and 7 templates** (was 21/3/4); the tool surface
is digest-pinned in `TOOL_NAMES`/`tool_surface_digest` and checked by the server's own test, the
engine's `/v1/mcp/status` row and `/v1/mcp/verify` (dual-era round trip). `INSTRUCTIONS_VERSION` is
`codedon-mcp/3`.

The 11 `library_*` tools: `library_search`, `library_record`, `library_context`, `library_formats`,
`library_bundles`, `library_plan`, `library_evidence`, `library_attribution`, `library_copy`,
`library_licence_bundle`, `library_verify`. Every one is a thin `/v1/library` call; argument keys
match the contract and the shell's command registry. Four resources (`library://overview`,
`library://claims`, `library://formats`, `library://attribution`) and three templates
(`library-record://{id}`, `library-context://{id}`, `library-file://{id}/{path}`) expose the read
models to agents that prefer resources.

**Refused, with the owning phase named** (in `UNDECLARED`): `fmt_*` (phase B5), `repo_*` (its own
phase), `library_scaffold` / `library_job_*` / `library_vend` (phase B1b/B5 — they need the step-5b
job runner and workspace-manifest rewrite). A build must not advertise what it cannot honour.

---

## 7. Gates, with the commands

| gate | command | result |
| --- | --- | --- |
| format | `cargo fmt --all --check` | clean |
| lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| tests | `cargo test --workspace --locked` | green (all crates) |
| library gates (incl. PDF) | `cargo test -p codedon-library --features pdf --locked` | 39 unit + 9 fixture-tree + 3 parity + 1 report |
| engine library routes | `cargo test -p codedond --test library --locked` | 8 real-binary tests |
| deny | `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok |
| DAG | `python tools/check_dag.py` | 13 crates, every edge downward |
| licences | `pwsh tools/check-licence-gate.ps1` | AGPL fixture refused; allow-list proven |
| THIRD_PARTY | `python tools/gen_third_party.py --check` | drift-free |
| UI | `pnpm typecheck && pnpm lint && pnpm test && pnpm exec playwright test` | 164 Vitest; 52 passed / 2 skipped Playwright in both browsers |
| contract | `cargo test -p codedon-api --test contract` | 237 goldens, revision 8 |

**CI without the old checkout.** The semantic-replay fixture is the old engine's own output
(`tools/b1_reference_dump.py` runs `scraplibrary/tools/studio.py`). When `../scraplibrary` is absent,
the tests build a validated synthetic root from that fixture (322 entries, 4,518 payload records
with valid shapes/sums, 174 claims, 29 attribution rows, six real NOASSERTION notes, 204 format
rows, 6 bundles) and run the same comparisons, except the payload digest, which cannot be
reconstructed from the projection. `CODEDON_PARITY_SYNTHETIC=1` forces that path on a machine that
has the checkout; it was run here and passes (1,575 ranked rows, 322 projections). CI runs
`cargo test -p codedon-library --features pdf` and `cargo test -p codedond --test library` on
`windows-2025` and `macos-14`.

---

## 8. Measured numbers (one place)

Host: Windows, debug profile unless noted. Reproduce with
`cargo run -q -p codedon-library --features pdf --example b1_measure -- --root ../scraplibrary
--verify`.

| measure | value |
| --- | --- |
| open (allow-list read, validate, digest, index) | **197 ms** |
| search, 10 queries, limit 24 | **1.18 ms** average |
| empty query (322 highlights-first rows) | **0.29 ms** |
| all 322 record projections | **47 ms** |
| 10 context packs (default 8,192 B budget) | **642 ms** (64 ms each; the per-call API/usage JSON parse dominates) |
| verify (4,518 files, 76 MB) | **44.9 s cold / 2.1 s warm**, 0 problems |
| verify licence evidence (pinned clones) | **638 files re-hashed**, 0 problems |
| report render (Typst PDF + HTML + MD) | **8.2 s**, 23 pages, 1,382,036 B |
| catalog digest | `3862b625…dad0c` |

The context-pack cost is a named limit: the old engine also parsed these files per request, but a
future B1 patch should cache the parsed `api-signatures`/`usage`/`examples` maps (they are 3.6 MB /
1.2 MB / 0.4 MB). It is not a gate because the pack is an explicit action, not a keystroke path.

---

## 9. The no-cut ledger (what B1 did not land, and who owns it)

B1 is a phase, not the whole library product. Each row names the phase that owns the remainder; the
old app remains the product for them until then.

| old surface/capability | status in B1 | owner |
| --- | --- | --- |
| library browse, facets, search, compare, record detail/evidence/context | landed with parity captures | B1 |
| copy, licence bundle, verification | landed (licence-gated; 4,518 + 638 files verified) | B1 |
| PDF/report generation | landed (content coverage; page count not a gate) | B1 |
| MCP library read/context/evidence/attribution/copy/bundle/verify | landed (11 tools) | B1 |
| `library_scaffold` / `library_vend` / scaffold jobs (Use in project) | **not landed**; UI action disabled with the reason, MCP refuses with phase name | B1b/B5 (job runner) |
| compiled format proxies (`fmt_*`) | **not landed**; refused with phase name | B5 |
| repo-scraper surface (`repo_*`, scrapbooks) | **not landed**; refused with phase name | its own phase |
| extras views (wiki/workflows/corpora/tools/dependencies/app-docs/languages) | **not surfaced**; data files are read for the matrix/context only | B1b/B5 |
| `library.db` FTS5 payload/full-record search | **not built** (specified, reversible) | when full-text is a real requirement |
| context pack call-site/API extraction parity | **structure/quota parity only** | a B1 patch |
| the old 194-page hand-authored report | **not reproduced** (source absent; page count not a gate) | never; coverage replaces it |
| real-webview (WDIO) captures, macOS-run results | **not run here**; Playwright proxies both engines and CI covers both OSes | B7/release hardening |
| library performance at 100k-entries scale | not a B1 gate (322 entries; 4,518 files) | measured when data grows |

---

## 10. Honest limits and open items

1. **Two OSes:** every Rust and UI gate ran on this Windows host; macOS execution is CI
   (`macos-14`) plus the WebKit Playwright proxy, not a local run. The B1 code paths are
   platform-generic (no Windows APIs), but the evidence is explicit about what was executed here.
2. **Real webviews:** the Playwright Chromium/WebKit run is a proxy for WebView2/WKWebView, as in
   every earlier step; the WDIO launch-smoke path stays a release item.
3. **The old checkout is not in CI:** G2/G5 run from the committed old-engine projection fixture
   (§7). The real-data run (which also compares payload digests and re-hashes 4,518 + 638 files)
   was executed here and its numbers are in §8.
4. **Context pack** is structure-parity, not byte-parity with the old 2,145-line generator (§9).
5. **Report layout** is new: 23 pages vs 194 hand-authored pages; page count is not a gate by
   decision (the old HTML source is not in the repository and its browser/fonts were
   unreproducible).
6. **`verify` cold cost** is 44.9 s: the route runs it on the blocking pool with an in-flight guard
   and a digest-keyed cache; the UI shows the measured duration. It is not an open-time check.
7. **Copy writes through the library crate, not core's `WorkspaceFs`.** Core's boundary has no
   directory-creation primitive, so the engine resolves the target under a *trusted registered
   workspace*, canonicalises containment, then lets the library's copy code create directories and
   write (re-hashing every source byte first). This is recorded rather than silently widening core;
   if core grows `ensure_dir`, the copy should move onto it.
8. **`Use in project` is disabled**: the scaffold/vend job is real work (argv job runner, logs,
   cancel, process-tree kill, manifest rewrite), owned by B1b/B5.

---

## 11. Where B2 starts

B2 is the **receipts UI** (PARITY.md phases): list/detail/fail surfaces, export, dispatch/collect,
commit attachment, built on the `codedon-receipt` crate and the `/v1/receipts` routes that already
exist. B1 hands B2 the pieces it will reuse:

- the **report pattern**: one typed model → HTML/MD/PDF with pinned timestamp/fonts and a
  reproducibility gate (`crates/library/src/report/*` is the template for receipt renders);
- the **provenance card** style: digest, signed/unsigned state, "recorded vs re-checked" honesty;
- **Playwright capture parity** infrastructure (bridge fixtures + axe) and the compare-tray pattern;
- the **allow-list reader** and digest-drift discipline (`catalog_digest`/`library_drifted`), which a
  receipt's evidence bundle will mirror;
- the MCP **digest-pinned surface** and refusal list.

B2 should not link `codedon-library` from core or from `codedon-receipt`; the same DAG rule applies.

---

## 12. File map

**New crate** `crates/library` (`codedon-library`): `model.rs`, `paths.rs`, `root.rs`, `catalog.rs`,
`rank.rs`, `evidence.rs`, `records.rs`, `context_pack.rs`, `verify.rs`, `spdx.rs`, `copy.rs`,
`licence_bundle.rs`, `report/{mod,html,markdown,typst_pdf}.rs`, `error.rs`, `lib.rs`; tests
`fixture_tree.rs`, `search_parity.rs`, `report_real.rs`, `common/mod.rs`; fixtures
`tests/fixtures/search_parity.json`; examples `gen_report.rs`, `b1_measure.rs`.

**Contract**: `crates/api/src/library.rs` (43 types), `routes.rs` (+18), `error.rs` (+14 codes),
`contract.rs` (revision 8), `tests/support/fixtures.rs` (+55 cases), `contract/v1/*`.

**Engine**: `crates/engine/src/library.rs` (runtime, caches, wire mapping), `http/library.rs` (18
handlers), `http/mod.rs` (mounts), `Cargo.toml` (`library` feature), `tests/library.rs` (8
real-binary tests), `tests/support/library_fixture.rs`.

**MCP**: `crates/mcp/src/server.rs` (11 tools, 4 resources, 3 templates, refusals, digest).

**UI**: `src/lib/model/library.ts` (view-models + tests), `src/components/library/{LibraryView,
RecordView}.tsx`, `shell.css`, `ActivityBar/AppShell/shellReducer`, `lib/api/commands.ts`,
`src-tauri/src/commands/library.rs` + allowlist/capabilities, `e2e/library.spec.ts`,
`e2e/libraryFixtures.ts`, `e2e/bridge.ts`.

**Report**: `docs/report/` (pdf/html/md/typ/manifest), `LICENSES/typst-assets-*`.

**Tools**: `tools/b1_reference_dump.py` (old-engine projection dump), `tools/gen_third_party.py`
(regenerated), `deny.toml`, `THIRD_PARTY.md`, `.github/workflows/ci.yml` (two B1 gate steps).
