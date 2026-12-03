# Phase B8.1 evidence — SCM/Git parity

**Date:** 2026-12-02 · **Head at start:** `5342127` (+ the in-flight B7 tree on the shared workspace) ·
**Owner:** B8.1 (`crates/core/src/git.rs`, `crates/engine/src/http/git.rs`, `apps/codedon/src/components/scm/`,
`apps/codedon/src/lib/scm/`) · **Contract:** schema revision **15** (both B8.1 git types and the B8.2
terminal `kind` field, which was blessed in the same shared tree).

This file records what B8.1 landed, how it was proved, and what it deliberately does not do. It is
the paired artefact for `docs/PARITY-GAPS.md` §8 package **B8.1 SCM/Git** and for the two old
captures (`ide-scm`, and the review half of `ide-agents` — per-hunk attribution).

---

## 1. Verdict

B8.1 is **implemented and gated**:

| gate | result |
| --- | --- |
| the ten `/v1/git/*` routes (status, diff, hunks GET+POST, stage, unstage, commit, checkout, log, branches) | **PASS** — `crates/api/src/routes.rs` + `contract/v1/golden/Routes.json` (173 templates), contract gate green |
| argv-only git, no libgit2, no shell | **PASS** — every invocation is `Command::new("git")` + argv in `crates/core/src/git.rs`; `GIT_TERMINAL_PROMPT=0`, `GIT_PAGER=cat`, 30 s clock, process killed on expiry |
| confinement + secret refusal | **PASS** — `RepoPath::parse` (root-relative, no `..`, no `.git/.codedon`, no Windows reserved names) + `secret::classify_path`; route tests cover escape/metadata/`.env` refusals |
| max sizes | **PASS** — 8 MiB captured output, 512 KiB per patch, 500 files / 2,000 hunks, 20-context cap, 20/200 log page, 1,000 paths, 20,000-char commit, 200-char branch; the cut is reported (`truncated`, `files_truncated`, `hunks_truncated`), never silent |
| `base_sha256` stale checks | **PASS** — status `state_sha256`/`staged_sha256`, diff/hunks `base_sha256`; hunk decisions, stage/unstage path targets, commit and checkout all refuse a mismatch with `git_stale` + `expected`/`current` and write nothing |
| hunk conflict / wrong side / binary / cut | **PASS** — typed refusals with the file and hunk id in `details` |
| SSE changes | **PASS** — a successful mutation publishes `git.changed` (`EventType::GitChanged`, payload `workspace/operation/path`); the shell maps it to a SCM refresh (`eventEffect` → `refresh-git` → `gitRevision`) |
| engine route tests on a real temp repo | **PASS** — `crates/engine/tests/git.rs`, 11 tests, real `codedond` binary + real `git init` repos |
| core git unit tests | **PASS** — `crates/core/src/git.rs`, 17 tests (SHA-1 vectors, status both sides, hunk ids, stage/unstage/discard, stale guards, binary, detached HEAD, checkout refusals) |
| UI SCM panel | **PASS** — `components/scm/ScmView.tsx` (React Aria) over `lib/scm/model.ts`; activity bar entry; Vitest model suite (19 tests) + event-mapping test |
| `ide-scm` capture both webviews | **PASS (artifact)** — `docs/evidence/b8.1/ide-scm-chromium.png`, `…-webkit.png`, written by `e2e/scm.spec.ts` (committed) |
| axe / aria / keyboard | **PASS** — `e2e/scm.spec.ts`: axe wcag2a/aa zero, aria snapshot of the rail, keyboard `S`/`U`/`D`, discard confirmation, branch switch, commit-box gate |
| contract revision | **PASS** — revision 15, 450 goldens, 173 routes, 193 error codes; bindings regenerated (`Git*.ts`, `commands.json`) |
| Rust gates | see §6 (fmt/clippy/test/deny/DAG/licence/THIRD_PARTY) |

Known on-this-host limitation: the Tauri **shell crate** cannot be rebuilt while the B7 packaging
work is in flight (`commands/diagnostics.rs` is truncated at EOF and `crash/mod.rs` fails on the
`minidumper::Client` clone); that is out of B8.1's scope and untouched. The git command layer,
capability file, allowlist and command registry are written and reviewed against that build; the
webview bundle itself (Vite) and the Rust workspace build independently.

---

## 2. Engine routes (contract revision 15)

Ten routes on `codedon-core`'s argv-only git module. Reads need a registered workspace; mutations
need **trust** (like every other write) and publish `git.changed`.

| route | request | response | notes |
| --- | --- | --- | --- |
| `GET /v1/git/status` | `GitStatusQuery{workspace}` | `GitStatusResponse` | branch/upstream/ahead-behind, two-sided rows, summary, `state_sha256`, `staged_sha256`; detached HEAD is `branch: null` and the UI paints `detached HEAD` |
| `GET /v1/git/diff` | `GitDiffQuery{workspace,path,staged,context}` | `GitDiffResponse` | unified patch (512 KiB cap, `truncated`), `binary`, parsed hunks, `base_sha256`; missing removed paths are resolved through `git ls-files --error-unmatch` |
| `GET /v1/git/hunks` | `GitHunksQuery{workspace}` | `GitHunksResponse` | both sides, unstaged first by path, caps echoed in `limits`, `attribution` summary + per-row agent fields |
| `POST /v1/git/hunks` | `GitHunkDecisionRequest{workspace,path,hunk_id,decision,base_sha256?}` | `GitHunkDecisionResponse` | `stage`/`unstage`/`discard`; hunk id = SHA-1(`path\0header\0index\0side`) — the reference formula, so ids agree with the old engine for the same tree; already-staged is the idempotent `already_staged` no-op; `git_stale`/`git_hunk_conflict` on staleness; binary/cut rows have no actions |
| `POST /v1/git/stage` | `GitStageRequest{workspace,paths[{path,base_sha256?}]}` | `GitStageResponse` | `git add --`; per-path stale check before the mutation |
| `POST /v1/git/unstage` | `GitUnstageRequest{…}` | `GitUnstageResponse` | `git restore --staged --`; per-path stale check against the index patch |
| `POST /v1/git/commit` | `GitCommitRequest{workspace,message,amend,paths[],base_sha256?}` | `GitCommitResponse` | stages `paths` first; refuses an empty message, >20,000 chars and nothing-to-commit; never signs, never pushes; `base_sha256` is the status' `staged_sha256` |
| `POST /v1/git/checkout` | `GitCheckoutRequest{workspace,branch,create,base_sha256?}` | `GitCheckoutResponse` | branch-name validation (`[A-Za-z0-9._/-]`, no `..`, ≤200, starts alphanumeric), stale `state_sha256` guard, git's own refusal surfaces as `git_checkout_failed` with exit code + stderr |
| `GET /v1/git/log` | `GitLogQuery{workspace,limit?}` | `GitLogResponse` | `%H%x1f%h%x1f%an%x1f%aI%x1f%s`; an empty repository lists no commits instead of failing |
| `GET /v1/git/branches` | `GitBranchesQuery{workspace}` | `GitBranchesResponse` | locals with upstream ahead/behind and `current`; detached HEAD is `current: null` |

Error vocabulary added (16): `git_unavailable`, `git_not_repository`, `git_protected_path`,
`git_invalid_branch`, `git_empty_message`, `git_invalid_message`, `git_nothing_to_commit`,
`git_hunk_conflict`, `git_invalid_decision`, `git_invalid_hunk`, `git_patch_too_large`,
`git_stale`, `git_timeout`, `git_error`, `git_checkout_failed`, `git_output_limit` (plus reuse of
`file_secret_refused`, `file_not_found`, `binary_file`, `invalid_path`, `invalid_request`).

### Core implementation notes

- `crates/core/src/git.rs` is the domain layer: `GitRepo`, `RepoPath`, typed `GitStatus`/`GitDiff`/
  `GitHunks`/`GitBranches`, the review parser, the documented hunk id and the SHA-1 implementation
  (no new dependency — no libgit2, no `regex`, no `sha1` crate).
- stdout/stderr are drained on their own threads, so a large diff cannot deadlock the child behind a
  full pipe; the deadline kills and reaps the child, then joins the readers.
- `.codedon/` (the engine's own workspace marker) is not listed as a change; every other untracked
  file is (status runs `-uall`).
- A hunk decision replays the file's real patch preamble verbatim, so new files (`--- /dev/null`),
  renames (`rename from/to`) and binary markers keep git's own metadata.

---

## 3. UI — the SCM panel

`apps/codedon/src/components/scm/ScmView.tsx` is a main-area destination reached from the activity
bar (*Source control*). It is a two-pane layout mirroring the old `ide-scm` capture:

- **rail**: branch line (`main → origin/main ↑2 ↓1`, or `detached HEAD`), branch switcher, branch
  create, commit message + Amend + Commit (disabled with a stated reason when the message is empty
  or nothing is staged), `3 staged · 2 changes · 1 untracked`, the Staged changes / Changes /
  Untracked lists with per-row Stage/Unstage and Stage all / Unstage all, and the last 20 commits;
- **diff pane**: unified (CodeMirror 6 read-only, line numbers) or split (`@codemirror/merge`
  MergeView), the hunk list (both sides, real headers, two gutters, `+`/`−` colours,
  `\ No newline` markers), per-hunk Stage/Unstage/Discard buttons and the `S`/`U`/`D`/`↑`/`↓`
  keyboard matrix with the wrong-side refusal wording;
- **review/attribution**: a Review toggle shows the listing's attribution summary and a per-file
  chip: `agent sess-… · likely (tool_call) · heuristic, not proof` (confirmed = an engine fs write;
  likely = a reported write-tool location during the turn);
- **discard** is the only destructive verb and opens a modal React Aria `Dialog` for confirmation;
- after **every** decision the panel refetches (hunk ids are content-derived); `git_stale` and
  `git_hunk_conflict` refresh automatically and say so, `binary_file`/`git_patch_too_large` do not
  pretend a retry can work.

`lib/scm/model.ts` is the DOM-free view-model (grouping, glyphs, action table, keyboard mapping,
diff gutters, commit gate, branch rules, attribution label, refetch rules); `ScmView` renders it.

---

## 4. Agent review integration

The old product shared one hunk parser between `/api/git/hunks` and `/api/agents/review/hunks`, and
attached the ACP heuristic attribution to both. B8.1 restores the *engine half* on the git route so
the review surface is possible:

- `GET /v1/git/hunks` attaches `agent_session`, `agent_session_confidence` (`confirmed`/`likely`),
  `agent_session_source` (`fs_write`/`tool_call`) and `agent_session_at`;
- `codedon-agents` now records a `confirmed_paths` set for every `fs/write_text_file` the engine
  performs, and `AgentService::attribution_for(path)` prefers a confirmed match over the existing
  tool-location heuristic (unit-tested path matching; the live map shares the session runtime);
- the attribution is always labelled **heuristic** in the contract, the note and the UI — it is a
  review hint, never proof of authorship.

The agents' own *accept/revert* route and its Review tab remain B8.8 (out of this package's write
area); B8.1's contribution is the shared hunk model, the per-hunk ids and the attribution source.

---

## 5. Tests

| suite | result |
| --- | --- |
| `cargo test -p codedon-core --lib git::` | **17 passed** — SHA-1 FIPS vectors, hunk-id formula, path confinement/secret, status both sides + detached HEAD, real-repo diff, log/branches, deterministic hunk ids, hunk stage/unstage, discard-only-named-hunk, stale/wrong-side refusals, stage/unstage/commit/checkout, empty message/nothing-to-commit/stale index, checkout stale snapshot, binary, non-repository, no-newline parsing |
| `cargo test -p codedond --test git` | **11 passed** — status/diff/log/branches on a real repo; deterministic hunks + caps; hunk stage/unstage/discard; stale + wrong-side + bad-decision refusals; stage→commit→checkout end-to-end; untracked + commit-paths; untrusted reads-with-refusal; escape/metadata/`.env` refusals; non-repository workspace; empty-message/nothing-to-commit/branch rules/path caps; large-patch cut; `git.changed` on the event replay |
| `cargo test -p codedon-api` | **PASS** — revision 15 contract: 450 goldens, digest `fnv1a128:567b5e3518c4b56848d2db5ee8d3b203`, 173 routes, 193 error codes, serde round-trip, fail-closed vocabularies |
| Vitest `src/lib/scm/__tests__/model.test.ts` | **19 passed** — groups/glyphs/detached HEAD/counts, hunk action table, `S`/`U`/`D` mapping + wrong-side wording, refetch/refusal classification, gutters + no-newline, commit gate, branch rules, attribution label, truncation notes |
| Vitest `src/lib/api/__tests__/events.test.ts` | **2 passed** — `git.changed` maps to a SCM refresh (file/workspace families unchanged) |
| Vitest `src/lib/api/__tests__/commandClient.test.ts` | registry covers all 10 git commands; argument keys match `commands.json` |
| Playwright `e2e/scm.spec.ts` | Chromium + WebKit: aria snapshot of the rail, groups and counts, commit gate, keyboard stage/unstage, discard dialog + confirm, branch switch, review attribution, axe zero, capture written |

---

## 6. Gates run (measured on this host, 2026-12-02)

| gate | result |
| --- | --- |
| `cargo test -p codedon-core --lib git::` | **17 passed** |
| `cargo test -p codedond --test git` | **11 passed** (real binary + real `git init` repos) |
| `cargo test -p codedon-api` (unit + contract) | **PASS** — 73 unit, 8 contract; revision 15, 450 goldens, digest `fnv1a128:567b5e3518c4b56848d2db5ee8d3b203` |
| `cargo test -p codedon-agents` | **65 passed** (includes the attribution path-matching test) |
| `cargo fmt --all -- --check` | **PASS** (no diff) |
| `cargo clippy -p codedon-core -p codedon-api -p codedond --lib --all-targets -- -D warnings` | **PASS** for B8.1 code; the workspace-wide `--all-targets` run is blocked only by the in-flight B7 `crates/osverify` clippy errors (field-reassign/needless-borrow), not by B8.1 |
| `python tools/check_dag.py` | **DAG GATE PASSED** — 18 crates, every edge downward |
| `pwsh tools/check-licence-gate.ps1` | **PASS** — cargo-deny rejects the AGPL fixture (exit 4) |
| `python tools/gen_third_party.py --check` | **FAILED (external)** — the in-flight B7 dependency changes (osverify/minidumper/windows) are not yet in `THIRD_PARTY.md`; B8.1 adds no dependency |
| `cargo-deny check licenses` | **FAILED (external)** — rejects `MIT-0` introduced by the in-flight B7 graph; B8.1 adds no dependency |
| `pnpm typecheck` | **PASS** on the final tree (all three tsconfigs); the earlier B7 `DoctorInput.crash` errors landed before the final run |
| `pnpm exec vitest run` | 324 passed / 7 failed — all 7 are B7's in-flight crash/update settings tests and the stale generated `commands.json` missing B7's `update_check`; none are B8.1 |
| `pnpm exec vitest run src/lib/scm src/lib/api/__tests__/events.test.ts` | **21 passed** (19 model + 2 event) |
| `pnpm exec vitest run src/lib/api/__tests__/commandClient.test.ts` | B8.1's ten git wrappers cover the registry; the suite's one failure is B7's `update_check` missing from the stale generated `commands.json` (regeneration needs the blocked shell build) |
| `pnpm exec playwright test e2e/scm.spec.ts` (isolated preview) | **8/8 passed — Chromium 4 + WebKit 4**; axe zero, aria snapshots, keyboard S/U/D, discard dialog, branch switch, commit flow; captures written |
| full `cargo test --workspace -j 1` | see final report — the first parallel run hit the host pagefile (`os error 1455`), not a test failure; the single-job rerun is recorded in the final answer |

Shell-crate caveat (external, in-flight B7): `apps/codedon/src-tauri` does not build on this tree because
`commands/diagnostics.rs` is truncated at EOF, `crash/mod.rs` fails on `minidumper::Client`, and B7's TS
`DoctorInput.crash` is missing. B8.1's Tauri git proxies, allowlist entries, capability grants and
command-registry metadata are written and reviewed; the production browser bundle (Vite) and the Rust
workspace are what the gates above exercise. The bindings export regenerates the 35 `Git*.ts` files and
the git entries in `commands.json`; a full `pnpm bindings:check` is blocked by the same shell build.

---

## 7. What B8.1 deliberately does not do

- **No network verbs**: no fetch/pull/push/rebase/stash/blame — clone/pull remain the B8.7
  repository routes; the log is the history view.
- ~~**No line-level staging**~~ — **filled by the SCM gap phase** (2026-12-03, contract revision
  27): `POST /v1/git/lines` plus the diff's per-line checkboxes/ranges and
  `GET /v1/git/info`/`GET /v1/git/outline` for the Info/Outline inspector; see
  [`docs/gaps-scm-lines.md`](gaps-scm-lines.md). Still no three-way conflict editor: an unmerged
  row is listed and says it has no hunks to decide.
- **No whole-file discard route**: discard is per hunk (`POST /v1/git/hunks`), matching the old
  product.
- **No automatic refresh from the filesystem watcher for the SCM panel**: the panel refreshes on
  `git.changed`, after every action and on a 5 s poll; the watcher's `file.*` events still drive the
  explorer and open-buffer badges.
- **No git config/credential management** and never any secret material: the argv is fixed, the env
  is minimal, and credential-shaped paths are refused before git runs.
- The ACP Review *tab* (accept/revert per hunk) is B8.8; B8.1 supplies the shared hunk model and the
  attribution source it will consume.

---

## 8. Changed files (exact list for the integrated commit)

**New (B8.1):**

- `crates/core/src/git.rs`
- `crates/api/src/git.rs`
- `crates/engine/src/http/git.rs`
- `crates/engine/tests/git.rs`
- `apps/codedon/src/components/scm/ScmView.tsx`, `apps/codedon/src/components/scm/scm.css`
- `apps/codedon/src/lib/scm/model.ts`, `apps/codedon/src/lib/scm/__tests__/model.test.ts`
- `apps/codedon/src/lib/api/__tests__/events.test.ts`
- `apps/codedon/src-tauri/src/commands/git.rs`
- `apps/codedon/src/lib/api/generated/Git*.ts` (35 generated types)
- `contract/v1/golden/Git*.json` (36 goldens, including `GitChangedEventPayload`)
- `apps/codedon/e2e/scm.spec.ts`, `apps/codedon/e2e/scmBridge.ts`, `apps/codedon/e2e/scmFixtures.ts`
- `docs/evidence/b8.1/ide-scm-chromium.png`, `docs/evidence/b8.1/ide-scm-webkit.png`
- `docs/scaffold-b8.1-evidence.md`

**Modified (B8.1; the contract files are a shared union with B8.2's terminal types and must ride together):**

- `crates/core/src/lib.rs`
- `crates/api/src/lib.rs`, `crates/api/src/routes.rs`, `crates/api/src/contract.rs`,
  `crates/api/src/error.rs`, `crates/api/src/bindings.rs`, `crates/api/src/terminal.rs` (B8.2 field),
  `crates/api/tests/support/fixtures.rs` (B8.1 + B8.2 fixtures)
- `contract/v1/VERSION`, `contract/v1/CHANGELOG.md`, `contract/v1/schema.json`,
  `contract/v1/golden/Routes.json`, `contract/v1/golden/ContractInfo.json`,
  `contract/v1/golden/ErrorCodeVocabulary.json`, `contract/v1/golden/EventTypeVocabulary.json`,
  `contract/v1/golden/TerminalListResponse.json`, `contract/v1/golden/TerminalSessionView.json`,
  plus the new `contract/v1/golden/Terminal*.json` files from B8.2
- `crates/model/src/event.rs`, `crates/model/src/lib.rs`
- `crates/agents/src/service.rs`, `crates/agents/src/lib.rs`
- `crates/engine/src/http/mod.rs` (git mounts; also carries B8.2's terminal mount)
- `apps/codedon/src/components/ActivityBar.tsx`, `apps/codedon/src/components/AppShell.tsx` (SCM arm; AppShell also carries B8.2's dock terminal arm)
- `apps/codedon/src/lib/model/shellReducer.ts`, `apps/codedon/src/lib/model/shellController.ts`
- `apps/codedon/src/lib/api/events.ts`, `apps/codedon/src/lib/api/commands.ts`,
  `apps/codedon/src/lib/api/generated/commands.json`, `apps/codedon/src/lib/api/__tests__/commandClient.test.ts`
- `apps/codedon/src-tauri/src/commands/allowlist.rs`, `apps/codedon/src-tauri/src/commands/mod.rs`,
  `apps/codedon/src-tauri/tests/bindings.rs`, `apps/codedon/src-tauri/capabilities/main.json`
- `docs/PARITY-GAPS.md` (untracked document shared with the other B8 packages)

**Deliberately not B8.1 / must not be staged from this work:** `Cargo.toml`, `Cargo.lock`,
`crates/osverify/**`, `tools/{check_dag.py,gen_third_party.py,stage-sidecars.ps1}`,
`.github/workflows/**`, the B7 shell files (`src-tauri/src/{app,crash*,lib,platform,paths,runtime}.rs`,
`src-tauri/src/commands/{diagnostics,crash,update}.rs`, `src-tauri/tauri*.conf.json`,
`src-tauri/update.json`, `src-tauri/Cargo.*`), `contract/commands.json` + the B8.2 command/keymap
artifacts, the B8.2 terminal files under `src/components/terminal/**`, `src/lib/terminal/**`,
`e2e/{bridge,terminal*}.spec.ts`, and the B7 `docs/{installer,DISTRIBUTION,RELEASE}*.md` /
`docs/evidence/b8.2/**` files.
