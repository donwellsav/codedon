# Phase B8.7 — projects, clones, scrapbooks, repos and the library workflow

*Evidence record for PARITY-GAPS package **B8.7**. Audit date: 2026-12-03. Base commit `da0f3fa`
(phase B8.6). Contract schema revision **17 for the B8.7 landing**; the shared integrated tree was
re-blessed to **18** by phase B8.8 after B8.7 was blessed (the B8.7 routes and types are unchanged).
Nothing in this phase is committed by the phase author: the working tree is left uncommitted for
the root integrated commit.*

B8.7 closes the old product's core loop — **library → project → built artifacts → check/test** —
and the two remaining orchestration families (clones/repos and scrapbooks) that the rebuild had no
routes or UI for. It also enables the record action that was disabled through phases B1–B8.6
("Use in project") and declares the four MCP tools that were refused.

---

## 1. Scope landed

| family | old routes (`rust-engine.md:197-200`) | revision 17 routes |
| --- | --- | --- |
| projects | `GET/POST /api/projects`, `GET/DELETE /api/projects/<id>`, `rebuild`, `update`, `GET/POST spec`, `download`, `bundle`, `licence-bundle` (11) | `GET|POST /v1/projects`, `GET|DELETE /v1/projects/{id}`, `POST …/rebuild`, `POST …/update`, `GET|POST …/spec`, `GET …/download`, `GET …/bundle`, `POST …/licence-bundle` — **11** |
| repos / clones | `POST /api/repos`, `POST /api/clones`, `POST /api/clones/<name>/{pull,checkout}`, `DELETE /api/clones/<name>` (6 incl. the list) | `POST /v1/repos`, `GET|POST /v1/clones`, `POST /v1/clones/{name}/{pull,checkout}`, `DELETE /v1/clones/{name}` — **6** |
| scrapbooks | `POST /api/scrapbooks`, `GET /api/scrapbooks/<id>`, `add`, `import`, `remove`, `DELETE`, `report.md`, `report.pdf`, `bundle.zip` (9) | the same nine plus the additive `GET /v1/scrapbooks` list — **10** |

Route templates: **178 → 205** for this phase (`contract/v1/golden/Routes.json` at revision 17);
the integrated tree after B8.8 is **217** at revision 18. New error codes: 5
(`project_not_found`, `project_building`, `project_artifact_missing`, `clone_not_found`,
`scrapbook_not_found`; 194 → 199).

Files:

- `crates/api/src/projects.rs` (new wire types), `crates/api/src/routes.rs` (+27 route rows at the
  end of the table), `crates/api/src/error.rs` (+5 codes), `crates/api/src/lib.rs` (module +
  re-exports).
- `crates/engine/src/b8.rs` (new orchestration runtime: durable record index, project build jobs,
  git clone/pull/checkout, native scrapbook scanner/report/zip) and
  `crates/engine/src/http/projects.rs` (27 handlers); `crates/engine/src/lib.rs` and
  `crates/engine/src/http/mod.rs` wire the runtime and the router.
- `crates/engine/tests/projects.rs` (new real-binary gate, 4 tests).
- `apps/codedon/src/lib/model/projects.ts`, `components/projects/{ProjectsView.tsx,projects.css}`,
  `components/library/RecordView.tsx` (Use in project), `components/ActivityBar.tsx`,
  `components/AppShell.tsx`, `lib/model/shellReducer.ts`, `lib/api/commands.ts`, the Tauri
  `commands/projects.rs` + registry/allowlist/capability entries, and the command-client drift maps
  (`lib/api/__tests__/commandClient.test.ts`).
- Tests/evidence: `e2e/b8.projects.spec.ts`, `e2e/b8.projects.captures.spec.ts`,
  `lib/model/__tests__/projects.test.ts`, `docs/evidence/b8.7/{ide-projects,ide-record}.png`.
- Contract: `contract/v1/VERSION` (revision 17, digest
  `fnv1a128:6fe756444da3ba211fd516cb0d9165d6`), `CHANGELOG.md` (§17), re-blessed goldens,
  `crates/api/src/contract.rs` (`SCHEMA_REVISION = 17`).
- MCP: `crates/mcp/src/server.rs` — 32 → **37** tools (`library_scaffold`, `library_vend`,
  `repo_list`, `repo_create`, `repo_pull`), the `repo_*` and `library_scaffold/vend` refusal rows
  removed, digest re-pinned.

## 2. Engine semantics (what a build/clone/catalogue actually is)

### 2.1 Projects

A project row is a **definition plus an artifact index**; the built tree is the truth and the row
is written atomically (temp file + rename) to `<data>/b8/records.json` (the B3/B5 "files are truth,
the row is the index" rule). The build is a **native durable job** (`kind:"project"`) listed by the
existing `/v1/jobs` routes:

1. `POST /v1/projects` validates `confirm:"call"`, the registered **trusted** workspace
   (`B5Runtime::scaffold_root` — never a client path), a `[A-Za-z0-9_-]{1,64}` name and 1–24
   library picks; it refuses an existing destination without `force`.
2. It writes the row (`status:"building"`), submits a native job, and spawns the scaffold: the
   engine opens the configured library (`codedon_library::Library::open`), runs
   `codedon_library::scaffold` in a blocking task and, on success, writes a **deterministic
   STORE zip** of the built tree to `<data>/b8/projects/<id>/artifacts/<name>-bundle.zip` and
   records its SHA-256 and byte size.
3. `POST …/rebuild` re-runs the stored definition; `POST …/update` merges spec fields then
   rebuilds; `GET|POST …/spec` reads/replaces the definition **without** building;
   `DELETE` removes the row, the built tree and the artifact directory.
4. `GET …/download` serves the stored bundle zip; `POST …/licence-bundle` builds the library's
   native attribution ZIP (`codedon_library::licence_bundle`) and answers the manifest;
   `GET …/bundle` serves that zip.
5. One build per project: a second request while `status == "building"` is the new
   `project_building` (409).

A core-only build (feature `library` off) refuses a build with `library_not_configured`; the route
and the record still exist.

### 2.2 Clones and repos

Every clone is a real `git` child under `<data>/b8/clones/<name>` — argv only, no shell, no
caller path (the name is derived from the URL and validated like a project name). The remote URL
must be `https://`, `http://`, `git://`, `ssh://`, `git@…` or `file://` (the hermetic test's local
repository); whitespace/control characters and a leading `-` are refused. `POST /v1/clones` writes
the row and spawns the clone as a native `kind:"clone"` job; `pull` is `fetch --prune` +
`merge --ff-only @{upstream}` (a dirty divergence fails the job and records `last_error`);
`checkout` validates the ref (`[A-Za-z0-9._/@{}^~-]`, no leading `-`) and runs
`git checkout <ref>` synchronously. `POST /v1/repos` runs **clone → optional project scaffold in
one job** (`result.chained:true`), the documented one-job difference from the old engine's two
chained jobs.

### 2.3 Scrapbooks

The old engine's scrapbook was produced by the Python `reposcrap` worker. The rebuild has no such
worker (and no dependency on it): a scrapbook is a **native catalogue** of one registered
workspace directory — per file: path, size, SHA-256, language label and the SPDX licence detected
at the catalogue root — with:

- a generated `report.md` (header, counters, licence, 2,000-row table + truncation note);
- a deterministic **STORE zip** `bundle.zip` (fixed timestamp, sorted entries, CRC-32) of the
  catalogued files re-read from the workspace;
- a `catalogue.json` export (`kind:"codedon-scrapbook/1"`) that the additive `import` route merges
  into another scrapbook;
- `add` re-indexes (the old route's additive counterpart); `remove`/`DELETE` are confirm-gated.

The walk skips VCS/dependency/build directories (`SKIP_DIRECTORIES`), symlinks, `.codedon*` state
and credential-shaped filenames, caps at 20,000 entries / 64 MiB hashed per file, and records an
honest `note` when it truncates or skips. `GET /v1/scrapbooks/{id}` pages the catalogue at 200 rows
with `truncated`.

## 3. Refusals and confinement

| refusal | code | status |
| --- | --- | --- |
| a write without `confirm:"call"` | `confirmation_required` | 409 |
| an unknown/untrusted workspace root | `workspace_not_found` / `workspace_not_trusted` | 404 / 409 |
| `../escape` names, absolute/`..` scrapbook paths | `invalid_request` / `path_escapes_root` | 400 |
| a second build while one runs | `project_building` | 409 |
| a clone name/URL/pick that fails the engine's rule | `invalid_request` | 400 |
| a missing project/clone/scrapbook/artifact | `project_not_found` / `clone_not_found` / `scrapbook_not_found` / `project_artifact_missing` | 404 |
| an unconfigured library on a build | `library_not_configured` | 503 |
| **`GET /v1/scrapbooks/{id}/report.pdf`** | `report_pdf_unavailable` | 501 |

The PDF route is the **one dated refusal** in the family: this build has no PDF renderer and the
B5 library PDF renderer is for the library report, not a repository catalogue. The route exists,
is contract-shaped and answers the closed code; Markdown and the zip are the supported artifacts.
**Decision (2026-12-03):** PDF rendering of a scrapbook report is **not scheduled**; phase B8.9
(packaging) would be the owning phase if the product ever needs it. This is recorded here rather
than silently dropping the route.

No project record stores an absolute client path: the project destination is `workspace_root/name`
with `name` validated as a single component; a scrapbook path is normalised (`\` → `/`, no `..`,
no drive/UNC/`~`) and re-checked below the workspace root; clone directories are always
`<data>/b8/clones/<validated name>`. The tests assert the refusals write nothing.

## 4. Engine gate (`crates/engine/tests/projects.rs`, real `codedond` binary)

`cargo test -p codedond --test projects` — **4/4 passed** (2.48 s, host):

| test | proves |
| --- | --- |
| `project_build_is_a_durable_job_with_an_artifact_and_a_licence_bundle` | refusals (no confirm / `../escape` / bad pick) write nothing; a build is a job; the row reaches `ready`; the artifact SHA-256 matches the file; download is the stored zip (`PK`); spec read/write; licence bundle manifest + bundle zip; list; DELETE removes the tree and 404s afterwards |
| `project_refuses_an_untrusted_workspace` | a registered but untrusted workspace is refused before any write |
| `clones_pull_checkout_and_repo_import_chain` | real `git clone` of a local repository (`file://`), revision recorded, pull fast-forward, checkout by revision, `/v1/repos` chains clone + project build in one job, delete + `clone_not_found` refusals |
| `scrapbooks_index_report_bundle_import_and_delete` | native catalogue (3 files, MIT detected, Rust language label), `report.md`, STORE zip, the dated PDF refusal, export→import merge, `remove`, list, DELETE, not-found |

The engine test uses the committed `support/library_fixture` (a generated library root) for the
scaffold, so no 136 GiB checkout is required.

## 5. UI gate (`e2e/b8.projects.spec.ts`)

Both Playwright projects (Chromium = the WebView2 proxy, WebKit = the WKWebView proxy) drive the
production bundle against the typed bridge: **6/6 in each browser** (8.6 s / 10.6 s).

- the Projects rail (Projects / Clones / Scrapbooks tabs), a project's Status/Artifacts detail, the
  three action buttons, axe wcag2a/wcag2aa **0 violations**;
- the build form records `project_create` with `{name, picks, confirm:"call"}` and shows the job;
- the clone form + Pull record `clone_create` / `clone_pull` with the confirmation token;
- a scrapbook's catalogue table filters by language/path and never invents a row, axe 0;
- the keyboard path focuses the activity and activates a tab (`aria-selected`);
- the RecordView "Use in project" dialog starts `library_scaffold` with the record's pick and
  `library_vend` in the vendor mode, axe 0. `e2e/library.spec.ts` was updated from the old
  "disabled / phase B1b" assertion to the enabled action.

Committed captures (Chromium, written by `e2e/b8.projects.captures.spec.ts`):

- `docs/evidence/b8.7/ide-projects.png` — the rail, the project detail Status + Artifacts table.
- `docs/evidence/b8.7/ide-record.png` — the record action bar with **Use in project** enabled and
  its scaffold/vend dialog open.

Vitest: `src/lib/model/__tests__/projects.test.ts` — **10/10 passed** (status/build labels, byte
formatting, artifact sorting/presence, counts, name/pick validation and parsing, clone filter and
short revision, catalogue filter and licence). The command-client drift maps
(`src/lib/api/__tests__/commandClient.test.ts`, invocations + argument keys) were extended by the 17
new commands too; the **full suite is 36 files / 386 tests, all green**.

## 6. MCP

`crates/mcp/src/server.rs`: `TOOL_NAMES` 32 → **37**; `library_scaffold`, `library_vend`,
`repo_list`, `repo_create`, `repo_pull` are now `#[tool]` methods that call the same `/v1` routes
(with `confirm:"call"`), and the `repo_*` / `library_scaffold / library_vend` rows are removed from
`UNDECLARED` (only `fmt_*` and the protocol-level refusals remain). The digest test pins the new
count; `cargo test -p codedon-mcp --lib` — 8/8 passed.

## 7. Decisions, differences and remaining gaps

1. **Record index, not a new SQLite table.** The durable index is
   `<data>/b8/records.json`, written atomically, while the built tree/clone/catalogue are the
   truth files. This follows the phase B3 `stage.json` and B5 "files are truth" precedent and
   deliberately avoids a second source of truth; no migration is added. The route tests restart-
   read it indirectly through the engine API (a restart test for this row store is **remaining**,
   §8).
2. **Scrapbook = native catalogue, not the Python `reposcrap` output.** No Python worker is
   shipped by the rebuild; the catalogue, report and bundle are native and deterministic. The
   old worker's four scrape phases (scan/extract/policy/report) are **not** reproduced, and the
   old `report.pdf` is the dated 501 refusal above. `add`/`import` are the old engine's own
   documented additive routes.
3. **`POST /v1/projects/{id}/update` merges the spec then rebuilds** (one job). The old route
   wrote the definition/build rows; keeping one explicit rebuild makes the UI's action honest.
4. **The licence bundle is built from the project's picks**, recomputing payload hashes in the
   library (the old engine's rule); a `NOASSERTION` pick refuses the bundle (`licence_not_permitted`).
5. **`GET /v1/projects/{id}/bundle` regenerates the licence bundle** on every request (the old
   contract's wording) and `download` serves the stored scaffold artifact.
6. **UI types are hand-written** (`lib/model/projects.ts`) rather than generated: the additive
   revision-17 types are route-tested by the engine gate and not added to the 466 golden fixtures
   (they are not fixture-pinned). `pnpm bindings:export` must still run for the **command registry**
   (`commands.json`), which is generated from `tauri::command_metadata!` — see §8.
7. **Remaining for a later phase:** (a) a real `/v1/repos` scrape/extract policy (no owner phase
   assigned; PARITY-GAPS row "repo-scraper phase owner" is still open); (b) a restart test of the
   `records.json` index; (c) the `ide-home` "Start from the library" cards / intent→project flow
   (row 1 of the matrix, owned B8.10 per PARITY-GAPS); (d) real-webview WDIO screenshots (B8.10).

## 8. Gates run for this phase

| gate | result |
| --- | --- |
| `cargo test -p codedon-api --test contract` | 8 passed, 1 ignored — green at the integrated revision 18 (B8.7 blessed revision 17 first; B8.8 re-blessed the combined set; 217 route templates) |
| `cargo test -p codedond --test projects` | 4/4 passed |
| `cargo test -p codedon-mcp --lib` | 8/8 passed |
| `npx vitest run src/lib/model/__tests__/projects.test.ts` | 10/10 passed |
| `npx vitest run` (full suite, including the command-client drift test) | **36 files / 386 tests passed** |
| `npx tsc -p tsconfig.json` / `tsconfig.test.json` | this phase's files are clean (the full typecheck was run after the concurrent phase's `AgentPanel.tsx` edits settled) |
| `npx playwright test e2e/b8.projects.spec.ts --project=chromium` | 6/6 passed (axe 0) |
| `npx playwright test e2e/b8.projects.spec.ts --project=webkit` | 6/6 passed (axe 0) |
| `npx playwright test e2e/b8.projects.captures.spec.ts --project=chromium` | 2/2 passed, two PNGs written |
| `cargo check --manifest-path apps/codedon/src-tauri/Cargo.toml --lib` | passed (the shell command layer compiles with the 17 new commands) |
| `pnpm bindings:export` + `cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings` | `commands.json` regenerated for the 17 new commands (and B8.8's 12); the Tauri bindings suite (capability = allowlist, registry order, drift) is **4/4 green** after B8.8 added its capability/metadata rows; the committed-tree `bindings:check` is the **post-commit** rule (it can only be green after the root commit) |
| `python tools/check_dag.py --cargo …` | **PASSED** — 18 workspace crates, every edge points down |
| `tools/check-licence-gate.ps1 -Cargo …` + `cargo-deny check licenses` | **PASSED** (AGPL fixture rejected; live licence graph ok) |

**Integration note (honest):** this phase and phase B8.8 (agent workflow) were implemented
concurrently in the same working tree and intentionally left uncommitted for one root commit. The
contract revision 17 was blessed first (B8.8 took revision 18), so the B8.8 tree contains the
revision-17 types unchanged. A full-workspace `cargo test --workspace` must be run by the
integrator after both phases land; the per-crate gates above are this phase's evidence. The
shared route-count/revision guard in `crates/engine/tests/core.rs` (B8.8's file) passes at the
integrated state: `cargo test -p codedond --test core` = **10/10** after the route count was
corrected to 217.
