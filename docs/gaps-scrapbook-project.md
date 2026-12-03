# Gap record — the scrapbook `report.pdf` and the Project **Test** action

*2026-12-03. Two product gaps closed in one phase: the scrapbook `GET /v1/scrapbooks/{id}/report.pdf`
dated 501 refusal, and the missing **Test** action on the Projects surface. Both are app features; no
release work, no contract `VERSION`/golden edits (the batch's combined bless is owned by the
API-families phase), and one additive optional request field (`CheckRequest.path`).*

Sources closed:
[`PARITY-GAPS.md`](PARITY-GAPS.md) matrix row 2 (`ide-projects`: "no project *test* button") and the
B8.7 update block's named remainder (`GET /v1/scrapbooks/{id}/report.pdf` → 501
`report_pdf_unavailable`). The build-phase chrome and the B8.7 package rows are otherwise untouched.

---

## 1. Scrapbook `report.pdf` — a real, deterministic PDF

### 1.1 What was missing

B8.7 served `report.md` and the deterministic `bundle.zip`, and answered the PDF route with a
recorded, dated refusal:

```text
GET /v1/scrapbooks/{id}/report.pdf → 501 report_pdf_unavailable
"PDF rendering is not compiled into this build (feature `pdf`); the HTML and Markdown artifacts
are available"                                        (docs/scaffold-b8.7-evidence.md §7)
```

The engine's *library* report already has a Typst renderer (phase B1); the **scrapbook** report did
not, and the B8.7 note left it to a "B8.9 packaging" phase that never ran.

### 1.2 What landed

**One typed report document, two renderers.** `crates/engine/src/scrapbook_report.rs` (new) defines
`ScrapbookReport` — title, provenance line, generated date (the catalogue record's `updated_at`),
summary rows (id, root, path, files, directories, bytes, detected licence), the record's honest
note, the entry rows (path, bytes, SHA-256, language, licence) and the pre-cap entry count. The
Markdown writer (moved out of `b8.rs`) and the PDF writer both walk that value, so the two artifacts
cannot describe different catalogues. `b8.rs` builds it once per request from the stored catalogue
(`report_document(&record)`), and `report.md` is still written when the catalogue changes.

**The PDF renderer** uses `pdf-writer` 0.15.0 (MIT OR Apache-2.0; the step-by-step writer the Typst
exporter in `codedon-library` already uses — it is already in the lock and `THIRD_PARTY.md` through
`typst-pdf`, so this direct edge adds no crate and no lock entry). No browser, no Python, no child
process, no network. Design points:

- **Base-14 fonts, nothing embedded.** Helvetica (body/headings), Helvetica-Bold (headings) and
  Courier (SHA-256/metadata) with `/WinAnsiEncoding`; no font bytes, no font licence question, and
  two renders of one catalogue are byte-identical.
- **No clock.** The document date line and the `/CreationDate`/`/ModDate` metadata both come from
  the record's `updated_at`; no `/ID` is written. Determinism is asserted at the renderer level
  (two `pdf()` calls are equal) and at the route level (two `GET`s are equal).
- **Bounded.** The list is capped at [`MAX_REPORT_ENTRIES` = 2,000] (the Markdown cap, now a shared
  constant) and the remainder is stated (`(N more entries not shown)`); a hard
  [`MAX_PDF_PAGES` = 240] fail-safe stops the loop and states the truncation. Every value is one
  ellipsised line, so a hostile long path cannot wrap a page into unbounded text.
- **Escaping/encoding, stated.** PDF strings go through `pdf_writer::Str`, which escapes
  parentheses/backslashes (or emits a hex string when unbalanced); text is encoded to Windows-1252
  first (ASCII + Latin-1 pass through, the cp1252 punctuation block is mapped, other code points
  become `?` — the documented limit of not embedding a Unicode font). Markdown table cells escape
  `|`, backticks and control characters so a path cannot break the table.
- **Page layout**: A4, 44 pt margins, a footer with `codedon scrapbook report · <title> · page N`;
  each entry is a path line plus a monospace `sha256 <hex>  <bytes> B  <language>  <licence>` line.
- **Metadata**: `/Title`, `/Author` (codedon), `/Creator`, `/Producer` (`codedon (pdf-writer
  0.15.0)`), pinned dates.

**Routes** (`crates/engine/src/http/projects.rs`): `GET /v1/scrapbooks/{id}/report.pdf` now answers
`200 application/pdf`, `Content-Disposition: attachment; filename="<id>-report.pdf"`,
`Cache-Control: no-store`, and **`ETag: "<sha256 of the bytes>"`**. `report.md` gains the same
`ETag` (its own digest). Rendering runs in `spawn_blocking`; a missing catalogue stays
`scrapbook_not_found`. `report_pdf_unavailable` remains in the closed error vocabulary (a wire
artifact, now unreachable from this route) — removing it would be a contract change owned by the
batch bless.

**UI** (`apps/codedon/src/components/projects/ProjectsView.tsx`): the scrapbook detail has
**Download PDF** and **Download Markdown** actions. The shell command `scrapbook_report(id, format)`
(new, allowlisted, capability-granted) fetches the bytes over the loopback engine and returns
`{file_name, content_type, bytes, sha256, data_base64}`; the webview builds a `Blob` from the exact
bytes and saves it under the engine-suggested name, then reports the engine's SHA-256 in the status
line. No path is resolved and no file is written by the shell.

### 1.3 Evidence

- `crates/engine/src/scrapbook_report.rs` unit tests (9): Markdown content/escaping/hidden-entry
  note; PDF parseability with `lopdf`, deterministic bytes, page footer, pagination + truncation
  statement, pinned metadata, WinAnsi encoding, ellipsis bounds, date parsing. Text is asserted by
  **extracting it from the PDF** (`Document::extract_text`), not by string-searching the raw bytes.
- `crates/engine/tests/projects.rs` (real `codedond` binary, real socket): the existing scrapbook
  test now asserts `report.pdf` is 200/`application/pdf`, the filename, the `ETag` = SHA-256 of the
  body, `%PDF`, a parsed page count and extracted title/path/licence; and the new
  `scrapbook_report_pdf_matches_the_markdown_report` test covers parenthesised/bracketed/hashed and
  accented file names, the full SHA-256 of an entry, route-level determinism, and the Markdown/PDF
  content parity.
- Playwright `e2e/b8.projects.spec.ts::downloads the scrapbook report as a real PDF and as
  Markdown` in Chromium **and** WebKit: the download event, the engine-suggested file name, the
  recorded `scrapbook_report` arguments, and the SHA-256 status line.
- Capture: `docs/evidence/gaps-scrapbook-project/ide-scrapbook-report.{png,aria.txt}` (Chromium).
- **Committed artifacts** (so a reviewer can open the real output without the app):
  `docs/evidence/gaps-scrapbook-project/scrapbook-report-sample.pdf` (2,499 bytes, rendered by the
  production `ScrapbookReport::pdf`) and `scrapbook-report-sample.md` (759 bytes, the same document
  through the Markdown writer). `crates/engine/examples/gen_scrapbook_report.rs` regenerates both;
  the sample is fixed (no clock, no scan, no engine process).

## 2. Project **Test** action

### 2.1 What was missing

`PARITY-GAPS.md` row 2 (`ide-projects`) recorded: "no project *test* button (the separate
`/v1/checks` job covers check/test and the detail links to Jobs)". The Problems panel could run a
`test` check at the **workspace root**, but nothing ran it in the project's own directory, and the
project detail showed no test status.

### 2.2 What landed

**Engine — the existing checks family, one additive field.** `POST /v1/checks` gained an optional
`path` (`CheckRequest.path`, workspace-relative, `None` default) in
`crates/api/src/jobs.rs` + the bindings projection. `CheckService::start`
(`crates/engine/src/b3/checks.rs`) resolves it with `codedon_core::confine::resolve_inside` below
the registered, trusted workspace root, then runs the same `check::check_cwd` rule on that directory
and the same `check::plan`/job/parser/cache path. So the Test action is the existing
checks/jobs routes, not a new family:

- typed refusals before anything spawns: absolute/`..`/symlink-escaping paths → `400 invalid_path`
  (`codedon_core`'s confinement rules, mapped in `confine_code`), untrusted workspace →
  `workspace_not_trusted`, unknown kind → `check_invalid_kind`;
- a directory with no Cargo project → **`422 check_not_cargo`**, with the handler sentence now
  saying "no Cargo project was found under the requested directory, so there is no test command to
  run" — the honest typed refusal when no test command is detected (the engine runs Cargo checks
  only and never guesses another ecosystem's test command);
- the check record's `cwd_root_relative` is the project directory (`app`), which is how the UI
  attributes a record to a project; the job label names it (`cargo test (workspace/app)`).

**Two real defects found by running a real `cargo test` job** (both fixed, both needed for the
feature to be honest):

1. **The scaffolder generated invalid Rust.** `app/src/main.rs` interpolated the TOML `members`
   fragment inside the greeting's string literal, producing
   `println!("app — built from     "crates/alpha",");`. Nothing caught it because the scaffold's
   own check was recorded as `skipped`; the moment a project was actually built or tested it failed.
   Fixed in `crates/library/src/scaffold.rs` + `templates/app-main.rs`: a new one-line
   `member_list` token is the only one inserted into code, and a regression test asserts the
   greeting is exactly one string literal (`scaffold::tests::the_generated_main_is_valid_rust_source`).
2. **Job children could not link on Windows.** `codedon-jobs` starts children with
   `env_clear()` + `ENV_ALLOWLIST`; the allowlist had no `PROGRAMDATA`/`SYSTEMDRIVE`/
   `ProgramFiles` family, which rustc's MSVC linker discovery reads. `cargo check` never links, so
   checks passed — a real `cargo test` job failed with `linker link.exe not found`. The standard
   Windows install-location variables are now on the allowlist (documented in
   `crates/jobs/src/process.rs`; no `CODEDON_*` or credential name is added).

**UI.** The project detail gained a **Test** action and a **Test** status row. Test runs
`checksStart({root: project.root, kind: "test", path: project.name, refresh: false})`, announces
the durable job id, and reloads the workspace's checks. The status row is derived from the
existing `GET /v1/checks` records: the newest `kind: "test"` record whose root-relative `cwd` is the
project directory (exact or below), rendered as `<engine status> · check <id> · <finished_at>`; no
record is `not run`, and a local pass is never invented (the model helper is
`projectChecks`/`latestProjectTest`/`projectTestLine` in `src/lib/model/checks.ts`). The detail also
links **Open jobs** (the durable job) and **Open problems** (the Problems dock that reads the same
records). No `ProjectView` field was added, so the wire schema is unchanged for the view.

### 2.3 Evidence

- `crates/engine/tests/projects.rs::project_test_runs_a_real_test_job_and_refuses_without_a_cargo_project`
  (real binary, real jobs): an empty workspace refuses with `422 check_not_cargo`; a project built
  from a buildable fixture is tested with `cargo test --message-format=json` as a **real job**; the
  stored `check-result/1` is `kind: "test"`, `status: "pass"`, `cwd: "app"`, with the real argv, and
  is listed for its workspace; `../escape`, absolute and drive-qualified paths are `400
  invalid_path`; a missing directory is `422 check_not_cargo`; `deploy` is `422 check_invalid_kind`.
  A new `LibraryFixture::build_buildable()` gives the fixture crate a real `Cargo.toml` and one
  passing unit test (the default fixture keeps the historical manifest-less payload that the
  `/v1/library` assertions pin).
- `crates/engine/tests/support/library_fixture.rs` — the buildable variant (2 payload files,
  consistent stats/file counts).
- Vitest `src/lib/model/__tests__/checks.test.ts` — project-directory matching (exact/below/Windows
  separators), newest-test selection, `not run`/engine-status lines.
- Playwright `e2e/b8.projects.spec.ts::runs the project test through the check family, then links to
  Jobs and Problems` in Chromium **and** WebKit: the `checks_start` body is exactly `{root, kind:
  "test", path: "b8-app", refresh: false}`, the notice names the job, and both links open the
  expected surfaces; the first Projects test now also asserts the detail's engine test status.
  axe 0 in both. The whole focused Playwright run of `b8.projects.spec.ts` +
  `gaps.scrapbook-project.captures.spec.ts` was **18 passed, 2 skipped** (the two Chromium-only
  captures) in 18.1 s.
- Captures: `docs/evidence/gaps-scrapbook-project/ide-projects-test.{png,aria.txt}`, refreshed
  `docs/evidence/parity/ide-projects.{png,aria.txt}` and `docs/evidence/b8.7/ide-projects.png`
  (the fixture now carries the test record, so the old parity capture's detail shows the Test row).

## 3. Contract surface (blessed by the batch)

Two changes, both additive. The API-families phase owns the batch's combined
`SCHEMA_REVISION`/`VERSION`/golden update; it landed as **schema revision 25**
(`contract/v1/CHANGELOG.md`), which names `CheckRequest.path` and the report.pdf behaviour change
explicitly. This phase added the types/fixtures and did **not** edit `VERSION`, `schema.json` or a
golden (the golden-set count went 546 → 578 because of the API-families types, not this phase's):

| change | wire effect | golden effect |
| --- | --- | --- |
| `CheckRequest.path: Option<String>` (`skip_serializing_if = None`) | clients may send a workspace-relative cwd | **none**: the fixture leaves it `None`, so canonical `CheckRequest.json` is unchanged; `CheckRequest.ts` regenerated |
| `GET /v1/scrapbooks/{id}/report.pdf` behaviour 501 → 200 PDF | no type/route/code change | none |

No route was added, removed or renamed; no error code was added (the Project Test refusals reuse
`invalid_path`/`path_escapes_root`/`check_not_cargo`/`check_invalid_kind`/`workspace_not_trusted`).
`report_pdf_unavailable` stays in the closed vocabulary; it is simply unreachable from this route
now (removing an error code would be a breaking contract change).

## 4. Honest limits

- **PDF text is Windows-1252.** Paths/languages outside Latin-1 render as `?` (no Unicode font is
  embedded; this is recorded, and the Markdown/JSON catalogue keeps the exact UTF-8). A future
  change can embed a permissive font if the product needs CJK paths in the PDF.
- **The PDF lists at most 2,000 entries and 240 pages** — the same entry cap as the Markdown report;
  larger catalogues state the remainder. The PDF is rendered on demand (not cached to disk); two
  requests are byte-identical, so a cache would be free to add later.
- **Test is Cargo-only.** The engine refuses honestly (`check_not_cargo`) for a project with no
  Cargo project; npm/pytest/make test commands are not guessed. A project whose build failed still
  has a directory and can be tested; a project directory with a workspace-root `Cargo.toml` is
  tested at the project root (the `check_cwd` rule).
- **The check record carries no job id**, so the detail's persisted test row names the check id and
  time; the job id is announced by the start response and visible in Jobs. The job/check linkage is
  by the engine's event (`check.finished` carries both, `JobView` and `CheckResultView` are separate
  wire types).
- **Real-webview automation remains `[NOT RUN]`** with the rest of gate 4
  (`docs/parity/WEBVIEW-A11Y.md`); Playwright's Chromium/WebKit are the documented proxies. The
  downloads are exercised through the production bundle and the typed bridge (the same path the
  product uses).

## 5. Gates run

Host: Windows 11, Rust 1.99.0 (pinned toolchain), Node 26.13, Playwright Chromium + WebKit. The
concurrent API-families phase was finishing the same tree; results name it where it matters.

```text
cargo test -p codedond --test projects                      PASS 6/6 (incl. the two new tests)
cargo test -p codedond --lib scrapbook_report               PASS 9/9
cargo test -p codedon-library --lib scaffold                PASS 10/10 (incl. the new main.rs regression)
cargo test -p codedon-jobs --lib                            PASS 62 + 2 ignored
cargo test --workspace --locked -j 2                        PASS (batch run; this phase's own run reached only
                                                            the API-families help test, since fixed by its owner)
cargo clippy --workspace --all-targets --locked -- -D warnings
                                                            PASS
cargo fmt --all --check                                     PASS
cargo deny check                                            PASS (advisories ok, bans ok, licenses ok, sources ok)
python tools/check_dag.py                                   PASS (19 crates, every edge points down)
python tools/gen_third_party.py --check                     PASS
pwsh tools/check-licence-gate.ps1                           PASS (the AGPL fixture is rejected)
cargo test --features custom-protocol,fake-engine,crash-monitor -- --test-threads=1
                                                            PASS (shell: 164 lib + 4 bindings + 7 supervisor +
                                                            3 event_view + 3 dap_install_http + 1 b7_crash;
                                                            2 ignored operator gates)
cargo fmt --all --check / cargo clippy ... (shell)          PASS
cargo test --features ... (shell, default parallel)         one pre-existing PTY timing flake under load
                                                            (`terminal::tests::the_manager_streams_an_in_process_pty…`):
                                                            passes serially and in isolation; the parallel test-design
                                                            issue is already recorded in
                                                            `docs/gaps-terminal-fallback.md` §4
pnpm typecheck / lint / fmt:check / test                    PASS (Vitest 495/495 in 45 files)
pnpm test:e2e -- e2e/b8.projects.spec.ts e2e/gaps.scrapbook-project.captures.spec.ts
                                                            PASS 18, skipped 2 (the Chromium-only captures)
pnpm licenses:check / third-party:web:check                 PASS
pnpm bindings:export / bindings:check                       PASS (`scrapbook_report` in commands.json)
```

The contract goldens/`VERSION` were blessed by the API-families batch at **schema revision 25**;
this phase ran no bless and edited no `contract/` file. `cargo fmt` was run once over the tree
(including the new example); no workspace-wide command rewrites were left running.
