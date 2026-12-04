# gaps-reposcrap-watch — the persistent per-book index and the clone watcher

*Gap phase reposcrap-watch, 2026-12-03. Head `c00ce07`. App feature only; no release claim.*

The reposcrap gap phase (`docs/gaps-reposcrap.md`) shipped the four-phase pipeline and search, but
left three gaps the old product's scrapbooks had: the searched code index was **one shared
`<data>/reposcrap.db`** that a stale book rebuilt inline on the search path, there was **no
watcher** on a scraped clone, and the Scrapbooks panel had no index/update status. This phase
closes those three gaps additively; refresh stays fast-forward only (not changed).

## 1. The persisted per-book index

**One SQLite FTS5 database per scrapbook at `<data>/reposcrap/<name>/index.db`.** The file lives
inside the scrapbook's confined directory, so one corrupt index can only affect its own book and
`DELETE /v1/repos/scrap/{name}` (a directory removal) takes the index with it. Schema
(`REPOSCRAP_INDEX_FORMAT = "reposcrap-index/1"`):

| table | contents |
| --- | --- |
| `index_meta` | one row: format, book name, `commit_sha`, `indexed_at`, rows/files/candidates, `truncated` |
| `candidate_rows` | one row per candidate: id, `hash`, `payload_path`, kind, rows, files — the **incremental-update key** |
| `lines` (FTS5) | one row per non-empty line: candidate, kind, path, payload path, line number, text (`unicode61 remove_diacritics 2`) |

- **Incremental.** Extract and refresh call `index::write(book, limits, rebuild = false)`: inside
  one transaction it drops candidates the catalogue no longer lists, and re-reads a candidate only
  when its `(hash, payload_path, kind)` differs from the stored key. An unchanged candidate keeps
  every row, so a refresh of one crate in a 400-candidate book rewrites one candidate's lines, not
  the book. `index::write(rebuild = true)` is the full-rebuild path.
- **Search reads, never rebuilds.** `GET /v1/repos/scrap/search` opens each selected book's stored
  database read-only and runs FTS5 `MATCH` (`bm25` order, invalid expressions retried as quoted
  tokens joined by `AND`). A book whose index is missing, stale (built from another commit) or
  corrupt is answered from the bounded linear scan **for that call only**, and the response says
  so (`fts5: false` / `mode: "scan"`); it never blocks the search path on indexing work.
- **Corruption recovery.** A read opens with `PRAGMA quick_check`; a failure (or a file that is not
  even SQLite) is quarantined to `index.db.corrupt` and then removed, the row is marked
  `index.state: "corrupt"`, and search falls back honestly. `POST /v1/repos/scrap/{name}/reindex`
  is a durable B3 job (`reposcrap_reindex`) that rebuilds the one book and clears the flag. The
  write path quarantines and recreates too, so an extract/refresh repairs a corrupt cache instead
  of failing.
- **Bounded.** At most `max_rows = 2,000,000` line rows, `max_files = 20,000` files and 400 stored
  characters per line (`index::Limits`; the tests use a tiny instance to prove the flag). Reaching a
  bound stops indexing, stores what it has and records `truncated: true`; the response/row says
  `truncated` rather than claiming completeness.
- **Persistence is covered by a restart gate.** The index row (`indexed_commit`, counts, `db_bytes`
  derived from the file) is stored in `meta.json`, which is the index of the index; a missing file
  is reported `missing` even if the row said a write happened. The integration gate extracts,
  stops the engine, restarts on the same data directory, and proves FTS5 answers without a rebuild.

## 2. The clone watcher

`crates/engine/src/reposcrap/watch.rs` owns one `notify` recommended watcher for the engine run.
Each scrapbook's clone gets two watches: `<clone>/.git` non-recursively (HEAD, packed-refs, a
detached checkout) and `<clone>/.git/refs` recursively (branch and remote-tracking ref updates).
The worktree is deliberately not watched — a scrapbook pin follows commits, and an uncommitted edit
is not upstream movement — which also keeps the watch count at two per book and never walks
`.git/objects`.

- **Debounce, no busy loop.** Filesystem events are only a channel signal. A pure `Debouncer`
  records the last event time per book and releases a book after 750 ms of quiet; the pump waits on
  the event channel or **one** timer, so a burst (a fetch writes several refs) becomes one check
  and repeated events cannot queue duplicate work.
- **What "advanced" means.** `watch::read_advance(git_dir, pinned, branch)` resolves HEAD (direct
  sha or symbolic ref, loose then `packed-refs`) and `refs/remotes/origin/<branch>` and compares
  both with the pinned commit. The pump recomputes this on a signal, records
  `update_available` + `last_check` in `meta.json`, and never runs git itself.
- **Auto-refresh is opt-in per book and defaults off.** `POST /v1/repos/scrap/{name}/watch`
  persists `auto_refresh`; when it is on and the clone advances, the pump runs a refresh as the
  existing `reposcrap_refresh` B3 job. One automatic operation per book at a time (an in-flight set)
  and the job is awaited (bounded 10 minutes) before the slot is released, so an event burst or a
  duplicate signal cannot start a second job. The browser-free gate proves off-then-on behaviour
  and asserts `refresh_count` stays at one for one movement.
- **Manual check.** `POST /v1/repos/scrap/{name}/check` runs a bounded `git fetch --prune` when the
  clone has an `origin` remote (a clone without one, or a failed fetch, is reported
  `fetched: false` and still compared from local refs), records `update_available`/`last_check`,
  and returns the local/remote commits. It never plans, merges or re-extracts.
- **Honest unavailability.** If the platform watcher cannot be created or a root cannot be watched,
  `GET /v1/repos/scrap` reports `watcher.available: false`; the UI says "use Check now" instead of
  painting a watch it does not have. Watches are re-armed from `meta.json` on engine start, so a
  restart keeps watching every book.

## 3. Wire surface (blessed at revision 30)

Additive; **contract revision 30 is blessed** (`VERSION` `schema_revision=30`, digest
`fnv1a128:aced9c55dc01785f123003e1c9d97d69`, 641 golden cases, CHANGELOG section added).

- New routes (3): `POST /v1/repos/scrap/{name}/reindex` → `ReposcrapJobResponse`;
  `POST /v1/repos/scrap/{name}/check` → `ReposcrapCheckResponse`;
  `POST /v1/repos/scrap/{name}/watch` (`ReposcrapWatchRequest`) → `ReposcrapBookView`.
  Route templates: **283 → 286**.
- New types (5): `ReposcrapIndexView`, `ReposcrapLastCheckView`, `ReposcrapWatcherView`,
  `ReposcrapCheckResponse`, `ReposcrapWatchRequest`; new constants
  `REPOSCRAP_CHECK_FORMAT`, `REPOSCRAP_INDEX_FORMAT`.
- Extended views: `ReposcrapBookView` gains `index` (always), `update_available: bool`,
  `auto_refresh: bool`, and optional `last_check`; `ReposcrapListResponse` gains `watcher`.
- No error codes added: the reindex path reuses `unavailable` only for a SQLite build without FTS5
  (the linear scan still answers search).
- Tauri commands: `reposcrap_reindex`, `reposcrap_check`, `reposcrap_watch` (allowlist, capability,
  permissions, generated `commands.json`).
- Golden/fixture prep: 5 new fixtures and one updated `ReposcrapBookView`/`ReposcrapListResponse`
  bring `EXPECTED_CASE_COUNT` 636 → **641**. `crates/engine/tests/core.rs` now asserts 286 routes.

## 4. UI

The **Scrapbooks** panel (`ReposcrapPanel.tsx`) now paints, from the engine row:

- the persisted index state and counts (`ready`/`stale`/`missing`/`corrupt`, rows, files, on-disk
  bytes, indexed time, a truncation note), plus **Refresh index** (the reindex job) and
  **Check now** (the watch check);
- the update flag with `update available` (an `aria-live` row and a rail badge) and the last check;
- the watcher status (`watching N clone(s), 750 ms debounce`, or the honest unavailable sentence)
  and an **Auto-refresh when the watched clone advances** checkbox backed by the persisted setting;
- search keeps its own pending state (`Searching…`), so a long extract no longer disables the
  search box and a search no longer disables the extract/refresh controls; the "linear scan" note
  now explains a missing/stale index instead of claiming the build has no FTS5.

The API client (`apps/codedon/src/lib/api/commands.ts`) and the view-model
(`src/lib/model/reposcrap.ts`) carry the new types/labels; the Playwright bridge fixtures answer the
three new commands and the extended rows.

## 5. Tests and gates

- **Unit (engine lib, `cargo test -p codedond --lib reposcrap`):**
  `index::tests` — incremental update rewrites only the changed candidate (and the search sees the
  new line), corruption is quarantined on read and rebuilt on write, bounds truncate and set the
  flag, removed candidates are dropped; `watch::tests` — a 25-event burst coalesces to one due
  book (the **fake event source**), events are order-independent, HEAD/refs/packed-refs/detached
  HEAD advance detection.
- **Real-binary gate (`cargo test -p codedond --test reposcrap`):**
  `index_persists_across_restart_and_recovers_from_corruption` (extract → `index.db` inside the
  book → FTS5 → stop → restart on the same data → still FTS5 → corrupt the file → search falls
  back and the row says `corrupt` → reindex job repairs → FTS5 again);
  `watcher_marks_updates_and_auto_refresh_is_off_by_default_then_opt_in` (check up-to-date, upstream
  advance → manual check marks it and never refreshes, auto-refresh defaults off, opt in, clone
  fetch moves refs → the watcher runs exactly one refresh job that re-pins the book and moves the
  index to the new commit).
- **Browser:** `e2e/gaps.reposcrap.spec.ts` gains a Chromium + WebKit test for the index status,
  Refresh index, Check now, the update badge and the persisted auto-refresh checkbox (axe
  wcag2a/2aa = 0), and the keyboard test now focuses **Check now** and presses Enter. The
  `apps/codedon/src/lib/model/__tests__/reposcrap.test.ts` Vitest covers the three new labels.
- Gates run for this change: `cargo fmt --check` on every touched file, `cargo clippy` (engine
  lib/tests, API all-targets, shell all-targets) `-D warnings`, the focused tests, the full
  workspace test suite, `cargo deny check`, `tools/check_dag.py`, the licence-gate fixture,
  `tools/gen_third_party.py --check` (`notify` was already in the shipped graph via core; the engine
  edge adds no crate), `pnpm fmt:check`, `lint`, `typecheck`, `test`, `test:browser`, `playwright`,
  `build`, `licenses:check`, `third-party:web:check` and the shell fmt/clippy/test/deny gates. The
  **contract is blessed at revision 30** (see §7).

## 6. Honest remainder

1. **Refresh is still fast-forward only.** A diverged clone is refused (`reposcrap_diverged`); the
   watcher's auto-refresh runs the same refresh and therefore reports the same refusal as a failed
   job — never a rebase or a reset.
2. **The watcher observes refs, not the network.** It fires when the clone's git directory changes
   (an external `git fetch`, a merge, a checkout). An upstream advance the clone has not fetched is
   invisible until **Check now** or a manual refresh; there is no polling timer by design.
3. **The worktree is not watched** (dirty files are not upstream movement), and the watcher's two
   watches per book are capped at 256 books; beyond that `available` turns false and only Check now
   is offered.
4. **The index is a cache over the catalogue.** It is bounded (rows/files/characters) and a hit
   always agrees with `catalog.json`; a search cannot find a file the extractor excluded, and a
   truncated index answers from what was indexed.
5. **Auto-refresh executes the same extract writes as a manual refresh** (payload copies and the
   optional `_check` behaviour are unchanged); it is a convenience, not a background sync daemon,
   and it is opt-in per book (default off).
6. **The corruption quarantine keeps no history**: the bad file is renamed to `index.db.corrupt`
   and removed; there is no forensic copy and no partial-recovery read of a corrupt database.

## 7. Gate evidence (blessed revision 30)

Run on this host (Windows, toolchain 1.99.0, pinned by `rust-toolchain.toml`):

| gate | result |
| --- | --- |
| `cargo test --workspace --locked --offline -- -j 2` | **1616 passed, 0 failed** across 105 suites (contract included; the ignored tests are the documented opt-in/network gates) |
| `cargo test -p codedon-api --test contract` | **8 passed, 1 ignored** (`bless_contract` is the explicit bless command) |
| `cargo test -p codedond --lib` | **165 passed, 1 ignored** (includes the 4 `reposcrap::index` and 4 `reposcrap::watch` tests) |
| `cargo test -p codedond --test reposcrap` | **6 passed** (the 4 pre-existing phases + restart/corruption/reindex + watcher off→on) |
| `cargo test -p codedond --test core` | **10 passed** (the route-count guard now asserts 286 and the test is named for revision 30) |
| `cargo clippy -p codedond --lib --tests -D warnings` | pass |
| `cargo clippy -p codedon-api --all-targets -D warnings` | pass |
| shell `cargo clippy --all-targets --features custom-protocol,fake-engine,crash-monitor -D warnings` | pass |
| shell `cargo test --features custom-protocol,fake-engine,crash-monitor` | all pass (incl. the bindings registry) |
| `cargo deny check` | advisories/bans/licences/sources **ok** |
| `tools/check_dag.py` | **PASSED** (19 crates; the `codedond → notify` edge is external) |
| `tools/gen_third_party.py --check` | **PASSED** (notify was already in the shipped graph via core) |
| `tools/check-licence-gate.ps1` | **PASS** (AGPL fixture refused, exit 4) |
| `pnpm fmt:check` / `lint` / `typecheck` | pass |
| `pnpm test` (Vitest) | **530 passed** (46 files; includes `reposcrap.test.ts`) |
| `pnpm test:browser` | **60 passed** |
| `pnpm exec playwright test e2e/gaps.reposcrap.spec.ts` | **4 passed on Chromium and 4 passed on WebKit** (axe wcag2a/2aa, keyboard) |
| `pnpm build`, `pnpm licenses:check`, `pnpm third-party:web:check` | pass |
| `pnpm bindings:export` re-run | deterministic (only the three new commands appear) |

The blessed contract artifacts this change set carries:

```
contract/v1/VERSION:         schema_revision=30, schema_digest=fnv1a128:aced9c55dc01785f123003e1c9d97d69
crates/api/src/contract.rs:  SCHEMA_REVISION = 30
contract/v1/CHANGELOG.md:    ## schema_revision 30
contract/v1/golden/:         641 cases (5 added, 14 changed), Routes 286 templates,
                             ContractInfo {"version":"v1","schema_revision":30}
crates/engine/tests/core.rs: ROUTES.len() == 286
```

Blessing is two-pass because `ContractInfo::current()` embeds `SCHEMA_REVISION`: bump the constant,
run `cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture`, copy the
printed digest into `VERSION`, then re-run the contract test (green). The first bless pass (revision
29) is superseded by the second (revision 30); the only committed-state checks that remain locally
non-green are `pnpm bindings:check` (it regenerates and then requires the generated directory to be
clean in git, which needs the change committed; export itself is deterministic) and workspace-wide
`cargo fmt --all --check`, which also flags files another concurrent agent was editing in this shared
checkout (`crates/core/src/stage.rs`, `crates/engine/src/http/stages.rs`,
`crates/api/src/error.rs`) — every file this change touches is `rustfmt`-clean.
