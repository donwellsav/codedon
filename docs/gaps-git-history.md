# gaps-git-history — blame, the history graph and the remote verbs

*Gap phase git-history, 2026-12-03. Head `2b659c5`. App feature only; no release claim.*

B8.1's SCM panel (and the 2026-12-03 per-line/inspector gap) covered the working tree: status,
hunks, per-line staging, commit and checkout, with a 20-row recent-commit list. The reference
product's SCM surface also showed **who last touched each line** (blame), a **history graph** with
commit detail and changed files, and the **remote verbs** (fetch/pull/push). This phase fills those
three gaps in one additive `/v1/git` revision, all through the engine's argv-only
`codedon-core::git` (no shell, no libgit2, no credential prompt).

## 1. Blame

- `codedon_core::git::GitRepo::blame(path, rev)` runs
  `git blame --porcelain [<rev>] -- <path>` through the existing bounded runner, parses the
  porcelain records into one row per line (line, full/short commit, author, author time as RFC 3339
  UTC, summary, git's `boundary` flag) and caps the rows at `BLAME_LINES_MAX = 5,000`.
- An **uncommitted** line is reported exactly as git reports it: the all-zero object id and the
  author `Not Committed Yet`. A revision selector is validated before anything runs (no leading
  `-`, no `..`, no `:`, bounded length) so a query parameter can never become an option; a missing
  path is a typed `file_not_found`.
- `GET /v1/git/blame` (`GitBlameQuery` → `GitBlameResponse`, rows `GitBlameLineView`) is a plain
  authenticated read — no trust needed.

## 2. The history graph

- `GitRepo::history(branch, path, limit)` runs one `git log` with
  `--format=%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%D%x1f%s%x1e`, asks for one row more than the
  page (so `truncated` is real), parses parents, decorations, author identity/time and subject, and
  computes the graph:
  - **lanes** with the stable algorithm (a commit reuses its lane, its first parent inherits it,
    extra parents take free lanes or open new ones);
  - **parent edges** between page rows (`to` is absent when the parent is outside the page).
  Default 50 rows, max 500; a path filter and a branch/revision selector are both bounded.
- `GET /v1/git/history` (`GitHistoryQuery` → `GitHistoryResponse`) answers the page;
  `GET /v1/git/commit` (`GitCommitQuery` → `GitCommitDetailResponse`) answers identity, body and
  the changed files (`git show --name-status -z -M -m --first-parent` zipped with `--numstat`, so a
  rename keeps its old path and a binary patch has no line counts); `GET /v1/git/show`
  (`GitShowQuery` → `GitShowResponse`) reads one file's text at one commit, read-only, reporting
  binary content as `binary: true` with no lossy decode and capping the text at 512 KiB.
- A path a commit names that this host's `RootRelativePath` cannot represent is **counted**
  (`files_skipped`), never silently dropped.

## 3. The remote verbs

`GitRepo::remote(operation, remote, branch)` runs exactly three argv-only git invocations:

| verb | argv | safety |
| --- | --- | --- |
| fetch | `git fetch --prune --no-tags <remote>` | work tree untouched; remote-tracking refs move |
| pull | `git fetch …` then `git merge --ff-only <upstream>` | **fast-forward only**; a divergence is refused before any merge |
| push | `git push --porcelain --no-verify <remote> HEAD:<upstream-branch>` | **never forced**; behind/diverged/rejected is a typed refusal |

- Every invocation runs with `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `LC_ALL=C`, a null
  stdin, a **120 s** clock and the shared 8 MiB capture cap. There is no credential prompt path at
  all: a remote that needs one fails typed instead of hanging on a GUI dialog.
- The remote is resolved from the request, else the checked-out branch's upstream remote, else the
  only remote; zero remotes is `git_no_remote`, several without an upstream is `invalid_request`
  (name one), and a pull/push without a configured upstream is `git_no_upstream` — the tests assert
  that refusal, the UI explains it in place of the button.
- The URL shown in the remotes list is scheme+host+path only; git's captured output is passed
  through a redactor that strips URL userinfo and credential query values before it is returned or
  logged. No token, password or header value is ever recorded.
- Progress: every verb returns the bounded lines git produced (`RemoteStepView`,
  `REMOTE_STEPS_MAX = 200`, 4,000 chars/line) plus `ahead`/`behind` before the operation,
  `up_to_date`/`updated` and `duration_ms`. The verbs are **synchronous** (see §6).
- All three verbs need the workspace's **trust** (they mutate refs) and publish the existing
  `git.changed` event with `fetch`/`pull`/`push` as the operation, so the SCM panel and the editor
  refresh.

### Typed refusals added in this revision

| condition | error code | HTTP |
| --- | --- | --- |
| no configured remote | `git_no_remote` | 409 |
| no upstream on the checked-out branch | `git_no_upstream` | 409 |
| pull/push on a detached HEAD | `git_detached_head` | 409 |
| the remote refused authentication (and prompting is disabled) | `git_auth_failed` | 502 |
| local and remote histories diverged; nothing merged or forced | `git_diverged` | 409 |
| a push would not fast-forward (never forced) | `git_non_fast_forward` | 409 |
| remote rejected (protected branch, hook, stale ref) | `git_remote_rejected` | 409 |
| a revision selector is not valid/bounded | `git_invalid_revision` | 400 |
| an unknown remote name was requested | `git_invalid_remote` | 400 |

## 4. Routes and UI

Eight additive routes (275 → **283**) and nineteen new wire types; `contract/v1` revision **29**.

| route | request | response |
| --- | --- | --- |
| `GET /v1/git/blame` | `GitBlameQuery { workspace, path, rev? }` | `GitBlameResponse { lines: [GitBlameLineView], total_lines, truncated, binary }` |
| `GET /v1/git/history` | `GitHistoryQuery { workspace, branch?, path?, limit? }` | `GitHistoryResponse { branch?, path?, commits: [GitHistoryCommitView], edges: [GitHistoryEdgeView], lanes, truncated }` |
| `GET /v1/git/commit` | `GitCommitQuery { workspace, sha }` | `GitCommitDetailResponse { sha, short, parents, refs, author, author_email, author_time, subject, body, files: [GitCommitFileView], files_truncated, files_skipped }` |
| `GET /v1/git/show` | `GitShowQuery { workspace, sha, path }` | `GitShowResponse { sha, path, text, truncated, binary }` |
| `GET /v1/git/remotes` | `GitRemotesQuery { workspace }` | `GitRemotesResponse { current?, remotes: [GitRemoteView] }` |
| `POST /v1/git/fetch` | `GitRemoteRequest { workspace, remote?, branch? }` | `GitRemoteResponse { operation: GitRemoteOperationView, remote, branch?, ahead, behind, up_to_date, updated, steps: [GitRemoteStepView], steps_truncated, duration_ms }` |
| `POST /v1/git/pull` | same | same |
| `POST /v1/git/push` | same | same |

The SCM panel (`components/scm/ScmView.tsx`) is now one panel with React Aria `Tabs` and four
surfaces — **Changes / History / Blame / Remote** — and each surface is its own component:

- **History** (`ScmHistory.tsx`) paints one absolutely positioned SVG behind the row list: the
  engine's lane points and parent edges, not a re-derived layout. Rows are buttons labelled
  `short · subject · author, age · refs`; selecting one loads the commit detail (body, changed
  files) and a changed file loads the read-only `git_show` preview at that commit. "Load more"
  doubles the page up to the engine's 500-row cap. Empty repositories say so.
- **Blame** (`ScmBlame.tsx`) reads the **file open in the editor** (the active tab's path), shows
  the row strip (line, commit, author, age, summary, a boundary marker), a weight ramp as a shade
  and a `title` tooltip; pressing a row opens a modal `Dialog` with the commit facts and its files.
  "Go" opens the file at that line. No file open is an explicit empty state.
- **Remote** (`ScmRemote.tsx`) lists remotes (url, upstream, ahead/behind, tracking refs), gates
  each verb with a described reason (no remote / detached / no upstream / behind), runs it, and
  shows the bounded progress log. A typed refusal is rendered as an explained plan (auth, diverged,
  non-fast-forward, rejected, timeout), never as a bare error string.
- Accessibility: the surfaces are a labelled `TabList` (ArrowRight/ArrowLeft move, as the Playwright
  spec asserts), the graph and blame rows are buttons, the commit dialog is a focus-trapped modal,
  the verb buttons carry `aria-describedby` reasons, results are `role="status"`, and both browsers
  reach **axe 0** (wcag2a/aa) on every surface.

## 5. Tests and evidence

- **Core** (`cargo test -p codedon-core --lib git::`): **33 passed** — the 26 earlier tests plus
  blame parsing (boundary, reused metadata, the uncommitted row and invalid selectors), the
  history graph (merge parents, lanes, edges, truncation, path filter), commit detail
  (rename/old path/add-remove/binary), show (text, missing path, invalid revision), remotes and the
  verbs over a **real local bare remote** (push/fetch/pull, up-to-date no-ops, unknown remote),
  divergence/no-remote/no-upstream/detached typed refusals, the 401 authentication refusal (no
  credential prompt), and the redaction of URL userinfo and credential query values.
- **Engine** (`cargo test -p codedond --test git`): **19 passed** — the 14 earlier route tests plus
  the new routes end to end through a real `codedond` binary and real repositories: blame rows,
  history lanes/edges/truncation/path filter, commit detail and `git_show`, the remotes list, a
  **local bare remote** round trip (push → fetch → clone as a second workspace → pull),
  no-remote/no-upstream/detached/diverged/unknown-remote typed refusals, a 401 auth refusal typed
  as `git_auth_failed` with no credential echoed, and trust gating (reads allowed, verbs refused
  on an untrusted workspace).
- **Contract** (`cargo test -p codedon-api --test contract`): **8 passed / 1 ignored** — revision
  **29**, **636 golden cases**, **283 route templates**, digest
  `fnv1a128:9e2d5e282c1ebacb0f69cf97ffe41ff9`; `crates/engine/tests/core.rs` asserts the 283-route
  table, revision 29 and the mounted history/remotes routes.
- **Web** (`pnpm test`): **527 passed** — the SCM view-model suite adds history/blame/remote
  projections, lane colours, relative ages, verb gates/reasons, typed refusal plans and commit
  labels; the command-client drift test covers the eight new commands.
  `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm build` pass.
- **Browser** (`pnpm exec playwright test gaps.git-history.spec.ts`): **4/4 in Chromium and
  WebKit** — the four tabs are keyboard-reachable, History paints the engine's edges and opens a
  commit + read-only file preview, Blame reads the open file and opens the commit dialog, Remote
  runs fetch and shows the log, and a no-upstream branch explains the disabled pull; axe 0 in
  both. The existing `scm.spec.ts` (8) and `gaps.scm-lines.spec.ts` (4) still pass unchanged.
- **Captures**: `docs/evidence/parity/ide-scm.{png,aria.txt}` and
  `docs/evidence/b8.1/ide-scm-{chromium,webkit}.png` refreshed with the surface tabs;
  `docs/evidence/git-history/ide-scm-{history,blame,remote}.png` added.
- **Rust workspace**: `cargo test --workspace --locked` — every target green (105 `test result: ok`
  lines; the engine's pre-existing `exactly_one_of_three_racing_engines_wins` lifecycle test now
  polls for the winner's record instead of assuming the losers exited after it, a test-only
  stability fix). `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D
  warnings`, `cargo deny check`, `tools/check_dag.py`, `tools/gen_third_party.py --check`,
  `tools/check-licence-gate.ps1` and `tools/check_versions.py` pass. The shell crate's 164 lib tests
  and 8 integration suites pass with `--test-threads=1` (the pre-existing in-process PTY test flakes
  only under the parallel suite on this host; it passes in isolation and serialized). `pnpm
  bindings:export` is idempotent; `tools/parity.ps1 -SkipRun` regenerated the 35/35 report.

## 6. Honest remainder

> **Closed by the next phase (`docs/gaps-git-remote-jobs.md`, schema revision 31):** items 1 and 3
> below are no longer remainders. The remote verbs are durable B3 jobs (202 + `JobView`, job log,
> cancel/retry, interrupted honesty, settle-time credential scrub and typed result), and branch
> management exists (create/rename/delete local and remote-tracking, ahead/behind, upstream
> set/unset, typed refusals, never forced). The other items stand as written.

1. **The verbs are synchronous, not durable B3 jobs.** They are bounded at 120 s and return their
   progress lines in the response; the panel shows a busy state and then the log. A very slow
   remote therefore occupies one request for up to 120 s (and the engine's 64-request cap still
   applies) rather than landing in the job list. The B3 job list was not extended in this phase.
2. **Blame is the open editor file only**, at HEAD through the work tree. There is no
   blame-at-a-revision UI (the route accepts `rev` but the surface does not offer a revision
   control) and no blame for a file that is not open in the editor.
3. **No branch delete** (and no rename): branch creation remains `POST /v1/git/checkout` with
   `create: true`; a delete is not exposed because `git branch -d` would need its own unmerged
   refusal and the panel's branch list is a read. Branch create/delete from the remote surface is
   left out deliberately.
4. **Pull never merges or rebases.** A diverged branch is always a refusal; reconciling is an
   explicit user action in a terminal (or a future merge editor). Push never forces, so a
   rejected push is information, not something the engine retries.
5. **Authentication is whatever git already has** (credential helper, SSH agent). The engine
   never prompts and never stores a credential; a 401 is typed, with the remediation in the UI
   pointing at a terminal. `--no-verify` is passed to push so a local pre-push hook cannot run
   unnoticed by the engine's argv-only rule (the remote's own hooks still run server-side).
6. **Fetch is one remote at a time** and only updates remote-tracking refs; it does not fetch
   tags (`--no-tags`) or submodules. Pruning is on.
7. **Commit detail is first-parent for a merge commit** (`-m --first-parent`), so a merge shows
   its change against the first parent rather than a combined diff; the parents and graph are
   complete.
8. **The history page is a page**, not the whole graph: no infinite scroll, no jump-to-commit,
   no date filter. "Load more" doubles 50 → 100 → 200 → 400 → 500.
9. Real WebView2/WKWebView keyboard/IME delivery and screen-reader runs remain `[NOT RUN]`, as for
   the rest of the UI; Chromium and WebKit are the committed proxies.

## 7. Contract revision 29 (blessed)

- `contract/v1/VERSION`: `schema_revision=29`,
  `schema_digest=fnv1a128:9e2d5e282c1ebacb0f69cf97ffe41ff9`;
  `codedon_api::SCHEMA_REVISION = 29`.
- `contract/v1/CHANGELOG.md`: the `## schema_revision 29` section (eight routes, nineteen types,
  nine error codes, 283 templates, 636 cases).
- `crates/api/tests/support/fixtures.rs`: nineteen new fixtures
  (`GitBlameQuery/LineView/Response`, `GitHistoryQuery/CommitView/EdgeView/Response`,
  `GitCommitQuery/FileView/DetailResponse`, `GitShowQuery/Response`, `GitRemotesQuery/RemoteView/
  Response`, `GitRemoteOperationView/Request/StepView/Response`); `EXPECTED_CASE_COUNT` 617 → **636**;
  the `CapabilitiesView`/`StatusResponse` route count 275 → **283**; `ContractInfo` follows
  `SCHEMA_REVISION`.
- `contract/v1/golden/*` and `contract/v1/schema.json` regenerated by the bless test; `Routes`,
  `ErrorCodeVocabulary` and `ContractInfo` changed as described.
- `crates/engine/tests/core.rs`: the revision-29/283-route guard plus mounted
  `GET /v1/git/history` and `GET /v1/git/remotes` assertions.
- Shell: `apps/codedon/src-tauri` gains the eight proxies (registered, allowlisted, capability
  grants), `pnpm bindings:export` regenerated `commands.json` and the nineteen TypeScript
  projections.
