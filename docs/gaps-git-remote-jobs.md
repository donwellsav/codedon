# gaps-git-remote-jobs — durable remote jobs and branch management

*Gap phase remote jobs & branches, 2026-12-03. Head `f8576e1`. App feature only; no release claim.*

The 2026-12-03 `git-history` gap closed blame, the history graph and the remote verbs, but left two
named remainders: the verbs were **synchronous bounded requests** (one request occupied for up to
120 s, outside the B3 job list), and there was **no branch management** (no list of
remote-tracking branches, no create/rename/delete, no upstream control). This phase closes both in
one additive `/v1/git` revision (31), all through the engine's argv-only `codedon-core::git`, and
turns the remote verbs into **durable B3 jobs** with logs, cancellation, retry and interrupted
honesty.

## 1. The remote verbs are durable B3 jobs

`POST /v1/git/fetch|pull|push` no longer runs git in the request. The route:

1. resolves the workspace and refuses an untrusted one (before any job is created);
2. runs the **preflight** `GitRepo::remote_plan`: local reads only — resolve the remote, the
   checked-out/upstream state, the ahead/behind drift and the known divergence refusals — and
   builds the exact argv (`fetch --progress --prune --no-tags <remote>`, `pull --progress
   --ff-only --no-rebase --no-autostash --no-edit --no-tags <remote> <branch>`,
   `push --progress --porcelain --no-verify <remote> HEAD:<branch>`);
3. submits that argv to the B3 `JobRunner` as a **`git` kind** job (interactive admission class),
   with the prompt-free environment (`GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `LC_ALL=C`,
   `GIT_PAGER=cat`), a workspace cwd and the 120 s network clock;
4. answers **`202 Accepted`** with `GitRemoteJobResponse { workspace, operation, remote, branch?,
   ahead, behind, job }`.

From then on the ordinary B3 machinery owns the work:

| property | how |
| --- | --- |
| progress | git's own output is the job log (`GET /v1/jobs/{id}/log`; `--progress` forces object progress) |
| cancel | `POST /v1/jobs/{id}/cancel` persists the flag, then kills the process **tree** (git + ssh) |
| retry | `POST /v1/jobs/{id}/retry` re-runs the same stored argv as a new durable job; the `git` kind re-derives the prompt-free env, so a retry is never a credential-prompt path |
| interrupted | a crash mid-verb is recovered as `interrupted`; the result route reports no outcome and no refusal |
| admission | the job list/SSE (`job.phase`, `job.log_meta`) shows it beside every other job |
| audit | the settle hook appends one `git.remote` audit row (operation, remote, branch, job id, phase, exit code, timeout, up-to-date, refusal code) |
| eligibility | a refused/unknown/diverged request still answers synchronously (4xx) because no work started |

### The settle hook (`crates/engine/src/git_jobs.rs`)

The notice consumer calls `git_jobs::after_settle` for **every** settled `git`-kind row (not only
ones this request submitted, so a retried job is finalized the same way). It parses the stored
redacted argv back into `(operation, remote, branch)` and:

1. **scrubs the job log** of URL userinfo and credential query values with
   `codedon_core::git::redact_credentials`, rewriting the file when anything changed and
   invalidating the job service's cached reader, so a later log read never serves the pre-scrub
   bytes;
2. **classifies** a failed run from git's captured stderr with the same rules the synchronous verb
   used (`classify_remote_failure`): `git_auth_failed`, `git_diverged`, `git_non_fast_forward`,
   `git_remote_rejected`, `git_timeout`, `git_no_upstream`, …;
3. audits the row and, on success, publishes the existing `git.changed` event with the verb as the
   operation (the SCM panel's refresh signal).

### Reading the typed result

`GET /v1/git/remote-jobs/{id}` returns `GitRemoteJobResultResponse`:

```text
{ workspace, operation, remote, branch?, job: JobView, settled,
  outcome?: GitRemoteResponse, refusal?: GitRemoteRefusalView }
```

* while the job is queued/running: `settled: false`, no outcome/refusal (poll the row or subscribe
  to `job.phase`);
* succeeded: `outcome` is the familiar `GitRemoteResponse` — the observed ahead/behind **after** the
  operation, the bounded, credential-redacted progress lines, `up_to_date`/`updated` and
  `duration_ms`;
* failed: `refusal { code, message, exit_code?, stderr? }` — the same typed codes the synchronous
  route returned, never a bare error string;
* `cancelled`/`interrupted`: neither, because the work is genuinely unknown.

## 2. Branch management

The same revision exposes branch management over argv-only git, never forced:

| route | git argv | typed refusals |
| --- | --- | --- |
| `POST /v1/git/branches` | `git branch <name> [<start>]` | invalid name (`git_invalid_branch`), invalid start point (`git_invalid_revision`), existing name (`git_branch_exists`) |
| `POST /v1/git/branches/rename` | `git branch -m <from> <to>` | missing (`git_branch_not_found`), invalid name, existing target |
| `POST /v1/git/branches/delete` | `git branch -d <name>` (or `-d -r <remote>/<branch>`) | current branch protected (`git_branch_checked_out`), unmerged (`git_branch_not_merged`), missing (`git_branch_not_found`); `-D` is never passed |
| `POST /v1/git/branches/upstream` | `git branch --[no-]set-upstream-to` | missing branch, missing remote-tracking ref (`git_no_upstream`), malformed/non-confined upstream (`invalid_request`), no upstream to unset |

`branch_delete.remote_tracking: true` deletes only the **local** remote-tracking ref; the remote
itself is never touched (there is no server-side branch deletion in this phase). Every mutation
needs the workspace's trust, is audited (`git.branch.*`) and publishes `git.changed`. The branch
name and upstream validators are the same bounded ones the checkout route uses (no leading `-`, no
`..`, no `@`, no trailing `/`, printable ASCII set, 200 chars).

`GET /v1/git/branches` grows two additive fields:

* `GitBranchView.upstream` — the configured upstream ref;
* `GitBranchesResponse.remotes` — `GitRemoteBranchView { name, remote, branch, ahead, behind }`, the
  remote-tracking rows (symbolic `origin/HEAD` skipped) with the local counterpart's ahead/behind
  drift when that local branch tracks the same ref.

## 3. The SCM Remote surface

`ScmView`'s **Remote** tab is now two sections plus a durable-job card:

* **Job card** — the 202 row is followed by polling (`jobGet` + `jobLog`), then the typed result
  (`gitRemoteJob`). It shows the phase sentence, the job's progress log, Cancel (while live) and
  Retry (when the job service says retryable) with described reasons, the outcome headline and a
  typed refusal plan. An `interrupted` job says "whether the remote changed is unknown" and
  Retry is disabled; a cancelled job says the same about partial updates. No path claims success
  for work that did not settle.
* **Branches** — local and remote-tracking rows with upstream/ahead/behind, a React Aria
  `MenuTrigger` branch menu (Create/Rename/Delete/Set upstream/Unset upstream) and a modal dialog
  per action. The checked-out branch's Delete item is disabled and the panel explains the
  protection; a remote-tracking row offers a local-ref delete; dialogs are focus-trapped and
  `Escape` dismisses them.

The verb buttons keep their existing gates (no remote / detached / no upstream / behind) and every
button has an `aria-describedby` reason; the job, branch and dialog state are all `role="status"` /
`role="alert"` where appropriate.

## 4. Routes, types and contract

Five additive routes (286 → **291**) and twelve new types, plus additive fields on
`GitBranchView`/`GitBranchesResponse` and four new error codes. `contract/v1` revision **31**.

| route | request | response |
| --- | --- | --- |
| `POST /v1/git/fetch` | `GitRemoteRequest` | `202 GitRemoteJobResponse` |
| `POST /v1/git/pull` | same | same |
| `POST /v1/git/push` | same | same |
| `GET /v1/git/remote-jobs/{id}` | path id | `GitRemoteJobResultResponse` |
| `POST /v1/git/branches` | `GitBranchCreateRequest` | `GitBranchCreateResponse` |
| `POST /v1/git/branches/rename` | `GitBranchRenameRequest` | `GitBranchRenameResponse` |
| `POST /v1/git/branches/delete` | `GitBranchDeleteRequest` | `GitBranchDeleteResponse` |
| `POST /v1/git/branches/upstream` | `GitBranchUpstreamRequest` | `GitBranchUpstreamResponse` |

New error codes: `git_branch_not_found` (404), `git_branch_exists` (409),
`git_branch_checked_out` (409), `git_branch_not_merged` (409).

**The announced breaking change of this revision**: the three verb routes change their response
type and status (`GitRemoteResponse` 200 → `GitRemoteJobResponse` 202). `GitRemoteResponse` stays
on the wire as the settled outcome inside `GitRemoteJobResultResponse.outcome`. The CHANGELOG
section says exactly that.

## 5. Tests and evidence

* **Core** (`cargo test -p codedon-core --lib git::`): **37 passed** (was 33) — the new tests cover
  the branch listing (remote-tracking rows, `origin/HEAD` skipped, upstream drift), the typed
  branch lifecycle (create/rename/delete/upstream, checked-out protection, unmerged refusal,
  existing/missing/invalid names, remote-tracking delete), the remote plan's argv
  (progress flags, `--ff-only --no-rebase`, `HEAD:<branch>`, no force, network env) and the shared
  failure classification, and the log→steps/progress parsing with credential redaction.
* **Engine** (`cargo test -p codedond --test git`): **22 passed** — the three originals were
  reworked into job flows (202 → poll → result route) and new tests cover: a failed run's typed
  `git_auth_failed` refusal plus **retry as a new durable job** with the prompt-free env restored; a
  **cancel** of a hanging fetch that settles `cancelled` with no outcome/refusal; a **hard engine
  kill** mid-fetch whose job recovers as `interrupted` (result route: no outcome, no refusal); the
  full branch lifecycle through the routes including every typed refusal, the local-only
  remote-tracking delete, and trust gating (a refused request creates no job). The round-trip test
  adds the job-list-by-kind assertion and the job log's git output.
* **Contract** (`cargo test -p codedon-api --test contract`): **8 passed / 1 ignored** — revision
  **31**, **653 golden cases**, **291 route templates**, digest
  `fnv1a128:b88b35dad61fc482bfa7b807cdb7917c`; `crates/engine/tests/core.rs` asserts the 291-route
  table, the mounted branch/remote-job routes and the typed 400 for a malformed job id.
* **Web** (`pnpm test`): **534 passed** — the SCM view-model suite adds branch rows/labels/drift,
  delete/upstream refusals, the dialog titles, the durable-job phase notes (including interruption
  and cancellation honesty), the cancel/retry gates and the result/refusal headlines; the
  command-client drift test covers the five new commands and the changed verb return types.
  `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm build` pass.
* **Browser** (`pnpm exec playwright test gaps.git-remote-jobs.spec.ts gaps.git-history.spec.ts`):
  **14/14 in Chromium and WebKit** — the failed-job refusal + retry flow, the interrupted honesty
  (Retry disabled), the branch menu opened by keyboard, the create/rename/delete dialogs (Escape
  dismisses without a mutation, the checked-out branch's Delete is disabled with its reason), the
  reworked durable fetch on the Remote tab, and the three history/blame tests; axe 0 in both.
* **Captures**: `docs/evidence/git-remote-jobs/ide-scm-{jobs,branches}.png` added;
  `docs/evidence/git-history/ide-scm-remote.png` and `docs/evidence/parity/ide-scm.png` refreshed
  (the parity aria snapshot is rewritten by the same test).
* **Rust workspace**: `cargo test --workspace --locked --no-fail-fast` — **106/106 test targets
  green** (including `codedond --test git` 22 and `--test core` 10). `cargo fmt --all --check`
  passes. `cargo clippy --workspace --all-targets --locked -- -D warnings` is green for this
  phase's crates/targets (`codedon-core`/`codedon-api`/`codedon-jobs` all-targets and `codedond
  --lib --test git --test core`); a concurrent agent's new `dap_real` test still carries one
  `print_literal` lint in its own code at the time of writing, which is outside this phase. The
  rest of the gate passes: `cargo deny check`, `tools/check_dag.py`,
  `tools/gen_third_party.py --check`, `tools/check-licence-gate.ps1` and
  `tools/check_versions.py`, `pnpm bindings:export` is idempotent, and the shell's
  `--test bindings` is 4/4 with the lib 165/165 serialized (the known in-process PTY flake passes
  serialized).

## 6. Honest remainder

1. **Pull is one `git pull --ff-only` command now.** The old synchronous implementation ran
   `fetch`, re-read the drift, then `merge --ff-only`; the job form submits `git pull --ff-only
   --no-rebase --no-autostash <remote> <branch>`. Safety is unchanged (fast-forward only, never a
   merge commit, rebase or force, and git aborts a non-fast-forward before writing), but a
   divergence discovered **after** the fetch is git's own abort classified as `git_diverged`
   instead of a pre-merge refusal. `--no-autostash` keeps the work tree untouched.
2. **The outcome's ahead/behind is observed after the operation**, at result-read time, not the
   preflight the 202 carried. The 202's counts remain the preflight values.
3. **Log redaction happens when the job settles.** While a job is running, `GET /v1/jobs/{id}/log`
   serves git's own captured line; git itself anonymises URLs in its fatal messages, and the
   configured URL is never on the argv. After settle the file is scrubbed and the cached reader
   invalidated. A reader that fetched the log mid-run could have seen the pre-scrub line.
4. **Cancel is not transactional.** It kills the process tree, but a push may already have reached
   the remote; the UI says "whether the remote was partly updated is unknown", and the panel
   refreshes remotes after a settle.
5. **Retry is the generic job route**, so it re-runs the stored argv without re-running the
   preflight (which cannot be replayed from a job row). The prompt-free env is re-derived for the
   `git` kind; a retry whose repository changed (branch removed, remote renamed) fails typed from
   git and is classified by the settle hook. An interrupted job is never retried.
6. **Remote-tracking delete is local.** `remote_tracking: true` deletes `refs/remotes/<remote>/<branch>`;
   no route deletes a branch on the server.
7. **No tags, worktrees or submodules** are fetched or managed; fetch is still `--prune --no-tags`.
8. **Ahead/behind for a remote-tracking row** is the local counterpart's drift when that local
   branch tracks the same ref; an untracked remote branch reports 0/0 rather than inventing a
   direction.
9. **The branch menu lives in the SCM Remote surface**, not the status bar. The reference
   product's status-bar branch menu is still not built.
10. Real WebView2/WKWebView keyboard/IME delivery and screen-reader runs remain `[NOT RUN]`, as for
    the rest of the UI; Chromium and WebKit are the committed proxies. Playwright drives the bridge,
    not a real engine: the job polling protocol is covered end to end by the engine tests, and the
    browser tests cover the panel's rendering of each settled shape.

## 7. Contract revision 31 (blessed)

- `contract/v1/VERSION`: `schema_revision=31`,
  `schema_digest=fnv1a128:b88b35dad61fc482bfa7b807cdb7917c`; `codedon_api::SCHEMA_REVISION = 31`.
- `contract/v1/CHANGELOG.md`: the `## schema_revision 31` section (five routes, twelve types,
  four error codes, 291 templates, 653 cases, and the announced verb response change).
- `crates/api/tests/support/fixtures.rs`: twelve new fixtures
  (`GitRemoteBranchView`, `GitBranchCreateRequest/Response`, `GitBranchRenameRequest/Response`,
  `GitBranchDeleteRequest/Response`, `GitBranchUpstreamRequest/Response`,
  `GitRemoteJobResponse`, `GitRemoteRefusalView`, `GitRemoteJobResultResponse`); the changed
  `GitBranchView`/`GitBranchesResponse` fixtures; `EXPECTED_CASE_COUNT` 641 → **653**; the
  `CapabilitiesView`/`StatusResponse` route count 286 → **291**.
- `contract/v1/golden/*` and `contract/v1/schema.json` regenerated by the bless test.
- `crates/engine/tests/core.rs`: the revision-31/291-route guard plus mounted branch/remote-job
  route assertions.
- Shell: `apps/codedon/src-tauri` gains five proxies (`git_remote_job`, `git_branch_create`,
  `git_branch_rename`, `git_branch_delete`, `git_branch_upstream`), the changed `git_fetch/pull/push`
  return types, registered commands, allowlist and capability grants; `pnpm bindings:export`
  regenerated `commands.json` and the TypeScript projections.
