# gaps-reposcrap — the native repository scraper: add → scan → extract → refresh

*Gap phase reposcrap, 2026-12-03. Input rows: `docs/PARITY-GAPS.md` (repo-scraper phase owner open;
B1b's native index named the missing four-phase pipeline), and the old tool's read-only contract
[`scraplibrary/docs/repo-scrapper.md`](../../scraplibrary/docs/repo-scrapper.md).*

The old engine's repo scrapes were produced by a Python `reposcrap` worker. The rebuild ships no
Python (PARITY:131). Phase B1b replaced it with one bounded catalogue, but recorded honestly that the
**four-phase pipeline was not reproduced** (`docs/gaps-library.md` §6.4). This phase closes that gap
in Rust:

| phase | what it does | writes |
| --- | --- | --- |
| **add** | `git clone --depth N [--branch B] -- <url> <data>/reposcrap/<name>/repo`; name defaults to the URL basename; existing names are refused unless `force` | `meta.json` (url, commit, branch, commit date, clone date, depth) |
| **scan** | static detection only; no bytes copied and no repository code run | `scan.json` |
| **extract** | licence gate + payload copy + hashes + records; optional `cargo check` | `scraps/`, `catalog.json`, `inventory.min.json`, `llms.txt`, `ATTRIBUTION.md`, `REPORT.md` |
| **refresh** | fetch + `merge --ff-only` (refuses divergence), candidate diff, rewrite only what changed | `CHANGES.md`, re-pinned records/meta |
| **search / context / list / report** | FTS5 over catalogued files with a linear fallback; a deterministic byte-bounded pack; the report through the existing PDF renderer | `reposcrap.db` (a cache) |

Everything lives in the engine: `crates/engine/src/reposcrap/` (git, detection, licence, extraction,
refresh, search, context, report) and `crates/engine/src/http/reposcrap.rs` (thin handlers). The
Library UI gains a **Scrapbooks** surface; the Tauri shell forwards typed commands only.

## 1. The four phases, precisely

### add

- `git` is argv-only (`tokio::process::Command`, `GIT_TERMINAL_PROMPT=0`, LFS skipped) with a 600 s
  clock and an 8 MiB capture cap; a missing binary is `git_unavailable`, a deadline `git_timeout`.
- The name is validated `[a-z0-9][a-z0-9._-]{0,63}` and joined below `<data>/reposcrap`; `..`,
  absolute names and names that would leave the directory are refused before any child runs.
- `depth` defaults to 1, `0` means full history, the accepted cap is 1000; `branch` rejects a leading
  `-`, `..` and whitespace.
- A URL is an explicit remote scheme (`https`, `http`, `ssh`, `git`, `file`) or an existing absolute
  local path. The recorded clone is real: `rev-parse HEAD`, the branch, and `%ct` → RFC 3339 UTC.
- The add is a durable B3 job (`reposcrap_add`); the row starts as `cloning` and becomes `added` (or
  `failed` with the clone's last stderr line).

### scan

- **Rust**: the root `Cargo.toml`; a `[package]` root candidate and one per `workspace.members`
  entry (literal paths and globs, `workspace.exclude` honoured). Per candidate: package
  name/description, entry guess (`[lib] path`, `src/lib.rs`, declared bins), declared
  lib/bin/test/bench/example targets, external dependencies, internal path dependencies resolved to
  candidate ids, the transitive closure, payload file count/bytes/lines/`#[test]` count. A payload is
  the manifest, build script, declared targets and `src/`.
- **JS/TS**: the root `package.json`; `workspaces` (`[...]` or `{packages: [...]}`) entries or one
  root package. Payload is `package.json`, config files, README and `src/`/`lib/` (else the package
  directory's own files). `workspace:*`/`file:` dependencies become internal edges by title or path.
- **Python**: `pyproject.toml` (PEP 621 or Poetry) or `setup.py`/`setup.cfg` → one module candidate,
  with the package directory (`src/<pkg>`, `<pkg>`, `src` or root), dependencies and entry files.
- **Docs**: `README*`, root Markdown, `docs/**` and reference directories (`rfcs/`, `adr/`,
  `architecture/`, `design/`, `specs/`), capped at 80 and deduped by content SHA-256; each doc is a
  `doc` candidate subject to the same licence gate.
- **Licences**: `LICENSE*`/`LICENCE*`/`COPYING*`/`UNLICENSE*` anywhere in the tree; the nearest file
  at or above a candidate wins, otherwise the root licence.
- **CI**: `.github/workflows/*`, `.gitlab-ci.yml`, `Jenkinsfile`, `.travis.yml`,
  `azure-pipelines.yml`, `appveyor.yml`, `.circleci/config.yml`, `bitbucket-pipelines.yml`,
  `.drone.yml`, `cloudbuild.yaml`, `Makefile` — inventoried only, never candidates.
- Caps (safety valves, not completeness): 400 candidates, 80 docs, 200,000 walked entries,
  600 payload files/candidate, 1 MiB per text file.

### extract

- Policy per candidate: `permissive` copies only when a licence **file** was detected and **every**
  component of a dual expression is allow-listed; `index-only` copies nothing; `all` copies and
  records `risk: "allow-listed" | "restricted" | "unknown"`.
- Allowlist: MIT, MIT-0, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, MPL-2.0, Unlicense, 0BSD,
  Zlib. A manifest's `license` declaration is never trusted on its own.
- Exclusions are the shared walker's: `.git`, `target`, `node_modules`, `vendor`, `dist`, `out`,
  build/cache directories, virtualenvs, `__pycache__`, symlinks, credential-shaped names, binary
  suffixes/NUL bytes and files over 1 MiB.
- Hashes are computed from the bytes actually written (or the source bytes for index-only
  candidates); a candidate's `hash` is SHA-256 over its sorted `(path, content hash)` pairs.
- Budget: default 32 MiB, accepted 1 B–1 GiB; candidates that no longer fit become index-only with
  the recorded reason.
- Records: one `scraps/<id>/SCRAP.md` per candidate (what it is, licence, dependencies/closure, how
  to use, build status, every file with its SHA-256, caveats), plus the catalogue aggregates.
- `check` (opt-in) runs `cargo check --quiet --package <name> --target-dir <book>/check-target` in
  the clone with a 600 s clock, and records `pass`/`fail`/`unverified`. It **executes the
  repository's build script and proc macros**; nothing is reported as passing unless it ran.

### refresh

1. `git fetch --prune` (unless `fetch:false`), resolve `@{u}` (fallback `origin/<branch>`), resolve
   the target commit.
2. If `HEAD` is not an ancestor of the target the route answers **`409 reposcrap_diverged` before
   any merge** — refresh is a fast-forward, never a rebase/reset.
3. A dry run reads the target tree through `git archive --format=tar` into a temporary directory,
   scans and compares it, then deletes it: the clone working tree, `HEAD`, the catalogue and
   `CHANGES.md` are untouched. The archive extractor refuses absolute/`..` entries and caps the tree
   at 256 MiB / 50,000 files.
4. A candidate is changed only when the hash over its catalogued pairs moves. Added/changed
   candidates are re-extracted; removed ones lose `scraps/<id>/`; unchanged payload trees are not
   rewritten (their records are re-pinned). The apply is a job (`reposcrap_refresh`).
5. `CHANGES.md` records the commit range, `git diff --name-status` (capped at 200 rows), the
   candidate-level diff and the payload updates; `meta.json` gains `previous_commit`,
   `refreshed_at`, `refresh_count` and `last_refresh`.
6. The search index is reindexed for that book after a successful apply (see the gap in §4).

## 2. Search, context, report

- **search** — SQLite FTS5 (`books`, `lines` with `bm25` ordering) over exactly what a catalogue
  lists: payload bytes for copied candidates, the pinned clone for index-only ones. `fts` (with a
  quoted-token `AND` retry for an invalid expression), `scan` (case-insensitive literal) and `regex`
  modes; `book`, `ext`, `limit` filters. If this SQLite build has no FTS5 the response says
  `fts5:false`, `mode:"scan"` and the linear scan answers.
- **context** — deterministic (no timestamps, no absolute paths, fixed order), byte-bounded
  (default 8 KiB, clamp 512 B–64 KiB) and honest: Identity / What it is / Entry points / API surface
  (lexical symbols) / Usage examples (grep) / Wiring / Risks / How to copy. Trimming happens in a
  fixed order (usage, then symbols beyond five, then a deterministic truncation marker) and is
  reported in `trimmed`/`truncated`.
- **report** — the existing `crate::scrapbook_report` typed document (`pdf-writer`, base-14 fonts,
  no embedded font, deterministic bytes) projects the catalogue, so `REPORT.md` and `REPORT.pdf`
  cannot drift. `GET .../report.md` and `.../report.pdf` serve the bytes.

## 3. Tests and evidence

Rust unit tests (`cargo test -p codedond --lib reposcrap`, 9 tests): licence classification incl.
dual forms and the allowlist policy; detection of a Rust workspace (members/globs/exclude, closure,
per-package licence), JS workspaces, Python module, docs dedupe/reference and CI; payload hash
stability; report Markdown **and** PDF from one document; name/URL/branch confinement.

Real-binary gate (`cargo test -p codedond --test reposcrap`, 4 tests) over a real `git clone` and a
real loopback socket:

- add (job) → scan (no payload) → extract (MIT copied, `crate-alpha` closure, hashes, index-only
  docs, report.md/pdf determinism, context determinism, FTS search + linear scan) → dry-run refresh
  (clone HEAD unchanged, nothing written) → applied refresh (fast-forward, `CHANGES.md`, only the
  changed payload rewritten, unchanged payload byte-identical, index follows the pin) → dry run up to
  date → delete;
- typed refusals (`confirmation_required`, `reposcrap_exists`, `reposcrap_not_found`,
  `reposcrap_candidate_not_found`, `invalid_request`) and the **diverged** refusal with the local
  commit preserved and the catalogue untouched;
- `extract --check` honest pass (or `unverified` with the reason when cargo is absent) and a doc
  candidate's recorded `unverified`;
- list + authenticated-route check.

Browser gate: `e2e/gaps.reposcrap.spec.ts` (3 tests, Chromium + WebKit) asserts the Scrapbooks
surface, the engine commands, the dry-run plan, the report/context/search calls, add-form validation
with the `confirm:"call"` token, delete, keyboard reachability and axe 0 — including the surface with
no library root configured. Committed captures: `docs/evidence/reposcrap/ide-reposcrap{,-refresh}`.

Contract gate: `cargo test -p codedon-api --test contract` → **8 passed / 1 ignored** at revision
**28** (617 golden cases, 275 route templates, digest `fnv1a128:61e9aeecba0df34463460b760dab7e21`);
`crates/engine/tests/core.rs` asserts the 275-template table and the mounted `/v1/repos/scrap`.
Full `cargo test --workspace`, `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` are green.

## 4. Honest remainder

> **Superseded 2026-12-03 by the reposcrap-watch gap:** items 1 and 3 were the index/watcher rows
> this phase left open. The shared `reposcrap.db` is now one persisted `<book>/index.db` updated
> incrementally (never rebuilt inline by search), and a `notify` clone watcher marks
> `update_available` and (per-book opt-in, default off) can auto-refresh. See
> [`docs/gaps-reposcrap-watch.md`](gaps-reposcrap-watch.md); the text below is the state at this
> phase's head (`c00ce07`) and is kept as history.

1. **No watcher.** A scrapbook is a snapshot; `refresh` is the only way it moves and there is no
   filesystem watcher on the clone (B8.7 clones are not watched either).
2. **Refresh is fast-forward only.** A diverged clone is refused (`reposcrap_diverged`); it never
   force-resets, rebases or destroys local commits. Untracked files in the clone are left alone.
3. **The search index is a cache, reindexed per book.** `refresh` rebuilds that book's index after a
   successful apply (not per-candidate as the old tool did); a stale/missing index is rebuilt on the
   next search. No embeddings — lexical only.
4. **The licence classifier is a content heuristic, not legal advice.** Modified texts, `NOTICE`/
   `PATENTS`, per-file SPDX headers, `license-file` indirection and odd dual statements can be
   misclassified; a false positive is possible. Verify before reuse.
5. **`--check` executes scraped code** (build scripts, proc macros). It is opt-in and never reported
   as passing unless the command ran.
6. **Detection is static.** Workspaces declared only through Bazel/Nx/Pants or generated manifests
   are missed; generated trees are excluded only by directory name; test counts are lower bounds.
7. **Dry-run on a huge repository is bounded.** The archive extract caps at 256 MiB / 50,000 files
   and the HTTP request keeps the ordinary 30 s deadline, so a very large target can time out (typed
   `git_timeout`/`file_too_large`) rather than silently plan a partial tree.
8. **Report content is the catalogue projection**, not the old tool's extra documentation/CI
   sections (those counts appear as summary rows); the PDF is the existing renderer, so no browser
   and no font embedding.
9. **Contract revision 28 is blessed in this change set** (see §5): the 24 fixtures, 617 golden
   cases, 275-route table, four error codes, `VERSION`/`schema.json`/`SCHEMA_REVISION`/`ContractInfo`
   and the `crates/engine/tests/core.rs` route-count assertion all agree.
10. **The UI's job progress is a poll of `job_get`**, not a server push: the panel polls a settled
    phase and the row is reloaded from the engine afterwards.

## 5. Contract revision 28 (blessed)

The additive wire change is recorded in the contract:

- `contract/v1/VERSION` — `schema_revision=28`, `schema_digest=fnv1a128:61e9aeecba0df34463460b760dab7e21`;
  `codedon_api::SCHEMA_REVISION = 28`.
- `contract/v1/CHANGELOG.md` — the `## schema_revision 28` section (eleven routes, twenty-four
  types, four error codes).
- `crates/api/tests/support/fixtures.rs` — 24 new fixture cases for the reposcrap wire types
  (`EXPECTED_CASE_COUNT` 593 → **617**); the `CapabilitiesView`/`CapabilityFeaturesView` route count
  refreshed 259 → **275**; `ContractInfo` follows `SCHEMA_REVISION` (28).
- `contract/v1/golden/{ErrorCodeVocabulary,Routes,ContractInfo,CapabilitiesView,…,Reposcrap*.json}`
  and `contract/v1/schema.json` — regenerated by the bless test.
- `crates/engine/tests/core.rs` — asserts **275** mounted route templates and the revision-28
  contract; a new assertion proves `GET /v1/repos/scrap` is mounted (200, not the router's 404).

Gate: `cargo test -p codedon-api --test contract` → **8 passed / 1 ignored** (617 golden cases).
The Scrapbooks UI keeps hand-written view-models in `apps/codedon/src/lib/model/reposcrap.ts`, so no
`ts-rs` projections were added; the Tauri registry (`apps/codedon/src/lib/api/generated/commands.json`)
was regenerated with the ten new commands.

**Routes (11 new templates; the table went from 264 to 275):**

```
GET    /v1/repos/scrap
POST   /v1/repos/scrap
GET    /v1/repos/scrap/search
GET    /v1/repos/scrap/{name}
DELETE /v1/repos/scrap/{name}
POST   /v1/repos/scrap/{name}/scan
POST   /v1/repos/scrap/{name}/extract
POST   /v1/repos/scrap/{name}/refresh
GET    /v1/repos/scrap/{name}/context/{id}
GET    /v1/repos/scrap/{name}/report.md
GET    /v1/repos/scrap/{name}/report.pdf
```

**Wire types (`crates/api/src/reposcrap.rs`, re-exported from `codedon_api`):**

`ReposcrapSourceView`, `ReposcrapLicenceView`, `ReposcrapBuildView`, `ReposcrapCandidateView`,
`ReposcrapBookView`, `ReposcrapCheckSummaryView`, `ReposcrapListResponse`, `ReposcrapAddRequest`,
`ReposcrapJobResponse`, `ReposcrapExtractRequest`, `ReposcrapRefreshRequest`,
`ReposcrapRefreshPlanView`, `ReposcrapFileChangeView`, `ReposcrapRefreshResponse`,
`ReposcrapDocView`, `ReposcrapCiView`, `ReposcrapGetResponse`, `ReposcrapSearchQuery`,
`ReposcrapSearchHitView`, `ReposcrapSearchResponse`, `ReposcrapContextQuery`,
`ReposcrapSymbolView`, `ReposcrapContextResponse`, `ReposcrapDeleteResponse`.

Constants: `REPOSCRAP_FORMAT` (`codedon-reposcrap/1`), `REPOSCRAP_SCAN_FORMAT`
(`reposcrap-scan/1`), `REPOSCRAP_CATALOG_FORMAT` (`reposcrap-catalog/1`),
`REPOSCRAP_SEARCH_FORMAT` (`reposcrap-search/1`), `REPOSCRAP_CONTEXT_FORMAT` (`repo-context/1`),
`REPOSCRAP_REFRESH_FORMAT` (`reposcrap-refresh/1`), `REPOSCRAP_DEFAULT_MAX_BYTES` (32 MiB),
`REPOSCRAP_MAX_MAX_BYTES` (1 GiB), `REPOSCRAP_CONTEXT_{DEFAULT,MIN,MAX}_BYTES`,
`REPOSCRAP_CANDIDATE_PAGE` (500), `REPOSCRAP_SEARCH_LIMIT` (1000).

**New error codes (`codedon_api::ErrorCode`):**

| code | status | when |
| --- | --- | --- |
| `reposcrap_not_found` | 404 | no scrapbook with that name |
| `reposcrap_exists` | 409 | the name/directory already exists and `force` was not sent |
| `reposcrap_diverged` | 409 | `HEAD` is not an ancestor of the tracked upstream |
| `reposcrap_candidate_not_found` | 404 | no candidate with that id in the catalogue |

No event type, MCP tool or settings key is added by this phase (the MCP surface is unchanged).
