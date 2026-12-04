# gaps-git-tags-worktrees — tags, worktrees, submodules and the status-bar branch control

_Gap phase tags/worktrees/submodules, 2026-12-04. Head `7b21c92`. App feature only; no release
claim, no commit._

The 2026-12-03 `git-remote-jobs` phase named three SCM remainders in its §6: **no tags, worktrees or
submodules**, and the **branch menu lived only in the SCM Remote surface** ("the reference
product's status-bar branch menu is still not built"). This phase closes all four in one additive
`/v1/git` revision (32), all through the engine's argv-only `codedon-core::git`, plus two new SCM
surfaces and the status-bar control the reference product had.

## 1. Tags

| route                      | git argv                                                                                                                   | typed refusals                                                                                                                                                                              |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /v1/git/tags`         | `for-each-ref --format=… refs/tags` and, when `remote` is given, `ls-remote --tags <remote>` (network, prompt-free, 120 s) | malformed remote name (`invalid_request`); git's own failure                                                                                                                                |
| `POST /v1/git/tags`        | `git tag <name> [<target>]` or `git tag -a -m <message> <name> [<target>]`                                                 | invalid name (`git_invalid_tag`), existing tag (`git_tag_exists`), bad target (`git_invalid_revision`), empty/oversized message (`invalid_request`/`git_invalid_message`), unknown revision |
| `POST /v1/git/tags/delete` | `git tag -d <name>` (local only)                                                                                           | missing local tag (`git_tag_not_found`)                                                                                                                                                     |

The listing is bounded (`TAGS_MAX` 500) and name-sorted. Local rows carry the resolved `target`
(the peeled commit for an annotated tag), its `short` form, an RFC 3339 `date` (tagger date for an
annotated tag; target commit date for a lightweight one) and `annotated`, plus the annotation's
`subject` when present. Remote rows are `git ls-remote` refs: `target` is the peeled object for an
annotated tag, `annotated` is inferred from the presence of the `^{}` ref, and **no date is
invented** — the remote object is not fetched, so its date is unobservable, and the UI says so.
The create route infers annotation from the message's presence: a message means `-a -m`, no message
means a lightweight tag. The target is validated (and checked to resolve) before git runs, so a
mistyped revision is a typed refusal, never a partially created tag. Deleting is local only:
there is no route that deletes a tag on a server, and the UI's remote row delete is disabled with
that reason. Mutations need the workspace's trust, are audited (`git.tag.*`) and publish
`git.changed`.

## 2. Worktrees

| route                           | git argv                                          | typed refusals                                                                                                                                                                                                                   |
| ------------------------------- | ------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /v1/git/worktrees`         | `worktree list --porcelain`                       | —                                                                                                                                                                                                                                |
| `POST /v1/git/worktrees`        | `worktree add [-b <branch>] <abs path> [<start>]` | escaped/invalid path (`git_worktree_invalid_path`), existing path (`git_worktree_exists`), branch already checked out (`git_branch_checked_out`), existing branch (`git_branch_exists`), missing branch (`git_branch_not_found`) |
| `POST /v1/git/worktrees/remove` | `worktree remove <abs path>` (no `--force`)       | current worktree (`git_worktree_current`), main worktree (`git_worktree_current`), locked (`git_worktree_locked`), uncommitted changes (`git_worktree_dirty`), unknown path (`git_worktree_not_found`)                           |
| `POST /v1/git/worktrees/prune`  | `worktree prune -v`                               | —                                                                                                                                                                                                                                |

**Confinement.** The engine has one configured worktrees root per workspace:
`<data>/worktrees/<workspace-id>` (the data directory is the engine's own, never the repository).
The add request's optional `path` is a **relative** path validated by the same
`codedon_core::confine::validate_relative` the file boundary uses — absolute paths, `..`, empty
segments, VCS names and Windows reserved names are refused with a typed `invalid_request` before
git is invoked — and it is resolved inside that root; when absent the engine derives a deterministic
directory name from the branch (unique-suffixed). The response's `root` names the configured
directory so the UI and a support run can see where worktrees go. A path outside the root is never
representable.

**Never forced.** Removal first lists the worktrees and refuses the current/main worktree, a locked
worktree (with git's lock reason), and a worktree whose `git status --porcelain` is non-empty
(`git_worktree_dirty`) before git runs; git's own refusals are re-classified into the same typed
codes if it still fails. `--force` is never passed. Prune's `-v` lines come from **stderr** and are
returned as the `pruned` evidence (the reason is captured in the git version's actual stream, not
assumed). Mutations need trust, are audited (`git.worktree.*`) and publish `git.changed`.

## 3. Submodules

| route                            | git argv                                                                                            | typed refusals                                                                              |
| -------------------------------- | --------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| `GET /v1/git/submodules`         | `submodule status` + `config --file .gitmodules --get-regexp` + bounded `status --porcelain` probes | —                                                                                           |
| `POST /v1/git/submodules/init`   | `submodule init [-- <path>]`                                                                        | no `.gitmodules` (`git_submodule_unavailable`), undeclared path (`git_submodule_not_found`) |
| `POST /v1/git/submodules/update` | `submodule update --init --checkout [-- <path>]` (network, prompt-free, 120 s)                      | same                                                                                        |
| `POST /v1/git/submodules/sync`   | `submodule sync [-- <path>]`                                                                        | same                                                                                        |

The listing joins `git submodule status` (marker `-` uninitialized, `+` commit differs) with the
`.gitmodules` declarations (`url`, `branch`) and probes each initialized submodule's work tree for
dirt (bounded to `SUBMODULE_DIRTY_MAX` 50 probes); a row carries `path`, `url?`, `pin`/`short`,
`commit?`, `dirty`, `state` (`uninitialized|initialized|modified`) and `branch?`. When the
repository has no `.gitmodules` the listing is `available: false` **and every action answers the
typed `git_submodule_unavailable` without calling git** — the honest "not applicable", not a
generic failure.

**Update is not literally `--ff-only`.** git's `submodule update` has no `--ff-only` option (it is
not in the command's option set), so the engine passes the safe form: `--init --checkout`, and
**never** `--force`, `--remote` or `--recursive`. That moves each submodule to the commit recorded
in the parent's index, and git refuses to overwrite local changes; no remote tip is pulled, and the
engine never recurses into nested submodules. The docs keep that wording rather than claim an
option git does not have. Actions are bounded synchronous requests (init/sync 30 s, update 120 s),
not durable jobs; the docs say so in §6.

## 4. The status-bar branch control

`StatusBar` now carries the reference product's branch item: the checked-out branch (or `detached
HEAD`), `↑ahead`/`↓behind` drift and a `●changes` dirty marker, fed by the same `GET /v1/git/status`
read the SCM panel uses and refreshed on `git.changed` (the shell's `gitRevision`, plus a 10 s
fallback poll). It renders **nothing** when the active workspace is not a git repository (or when the
fake bridge does not answer), so non-repository workspaces do not get a dead control.

The item is a React Aria `MenuTrigger`: keyboard focus opens the menu with Enter/Space and arrow
keys move between the local branches; choosing one calls `git_checkout`, choosing `Create branch…`
opens a focus-trapped dialog that validates the name with the shared `branchNameError` and then
creates **and switches** (create then checkout) — the two commands the SCM Remote branch menu already
uses. The accessible description names the branch, upstream and dirtiness; the note is a
`role="status"` live region. The SCM's own branch menu is unchanged, so both surfaces match: same
typed refusals (`git_checkout_failed`, `git_invalid_branch`, …) and same refresh signal.

## 5. Tests and evidence

- **Core** (`cargo test -p codedon-core --lib git::`): **40 passed** (was 37) — three new tests over
  real temporary repositories:
  - tags: list/create/delete, lightweight vs annotated (`date`/`target`/`subject`), typed
    invalid-name/exists/empty-message/bad-target refusals, the remote listing over a **local bare
    remote** (annotation inferred, target scoped, delete stays local);
  - worktrees: add/list/remove/prune with current/main protection, duplicate path, branch already
    checked out, existing/missing branch, dirty refusal, a **stale directory pruned** (git's
    `-v` stderr lines surfaced), and the typed path errors;
  - submodules: typed unavailable without `.gitmodules`, then a **real inner repository added as a
    submodule** over the local file transport (status/pin/URL/dirty probe), `init`/`deinit`/`update`/
    `sync`, unknown path and invalid action.
- **Engine** (`cargo test -p codedond --test git`): **25 passed** (was 22) — three new real-binary
  route tests: the tag lifecycle through the HTTP routes (create annotated/lightweight, list local +
  bare remote, invalid/duplicate/delete typed codes, trust gating 409), the worktree lifecycle
  (listing/current, add, duplicate 409, current 409, dirty 409, remove, prune, escaped path 400) and
  the submodule route matrix (unavailable 409, a real submodule commit, dirty state, unknown path
  404, init/deinit/update/sync).
- **Contract** (`cargo test -p codedon-api --test contract`): **8 passed / 1 ignored** — revision
  **32**, **677 golden cases** (was 653; 24 new types), **302 route templates** (was 291), digest
  `fnv1a128:b7c651cf3e04d573ec701f244e496b9d`; `crates/engine/tests/core.rs` asserts the
  302-route table, revision 32 and the mounted tag/worktree/submodule routes.
- **Web** (`pnpm test`): **548 passed** (was 534) — the SCM view-model suite adds tag/worktree/
  submodule/status-bar helpers (label/refusal/gate/summary, the remote-tag date honesty, the
  current/main/locked removal gates, the unavailable submodule gate, the status-bar label and the
  current-branch switch refusal); `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm build`
  pass.
- **Browser** (`pnpm exec playwright test gaps.git-tags-worktrees.spec.ts`): **4 tests in
  Chromium and WebKit (8/8)** — keyboard tag menu/create/delete with Escape dismissal and the
  read-only remote row, the worktree add/remove/prune flow and the submodule update evidence, the
  typed-unavailable submodule repository, and the status-bar branch menu/create-and-switch; axe
  (wcag2a/aa) 0 in both.
- **Captures**: new `docs/evidence/git-tags-worktrees/ide-scm-{tags,worktrees}.png` and
  `ide-statusbar-branch.png`; the parity `docs/evidence/parity/ide-scm.{png,aria.txt}` is refreshed
  by the same suite.
- **Rust workspace**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked
-- -D warnings`, `cargo test --workspace --locked --no-fail-fast`, `cargo deny check`,
  `tools/check_dag.py`, `tools/gen_third_party.py --check`, `tools/check-licence-gate.ps1`,
  `tools/check_versions.py` and the shell gates pass: `cargo test --workspace --locked --no-fail-fast
-j 2` is exit 0 with every target green, the shell lib is **190/190**, `--test bindings` is **4/4**
  (allowlist, capability and committed command registry current), and `pnpm bindings:export` is
  idempotent (a second export changed no file). `pnpm bindings:check` cannot pass in this
  deliberately-uncommitted tree: its gate is `git status` on the generated directory, so the new
  untracked projection files read as stale until whoever commits the batch adds them.

## 6. Honest remainder

1. **Remote tag dates are unobservable.** `git ls-remote` returns object ids only; the engine does not
   fetch remote tag objects just to date them, so remote rows carry `target`/`annotated` and no
   date — the UI states that instead of guessing.
2. **Tag creation targets HEAD from the UI.** The contract accepts an explicit `target` revision
   (validated), but the Tags dialog only creates at HEAD; an explicit non-HEAD target is a terminal
   command today.
3. **Update of a submodule is the safe checkout, not a literal `--ff-only`** (§3). It does not force,
   does not pull a remote tip (`--remote` is never passed) and does not recurse; a submodule that is
   ahead of its pin is checked out at the pin (git's normal detached checkout), and local changes are
   refused rather than overwritten.
4. **Submodule actions are bounded requests, not durable B3 jobs.** Init/sync use the 30 s clock and
   update the 120 s network clock; a very large submodule fetch could exceed the request deadline and
   is reported as git's timeout. The durable-job conversion is a later phase, like the old remote
   verbs were before revision 31.
5. **Worktree add paths are engine-derived or root-relative.** The UI sends no path, so the directory
   is derived from the branch under `<data>/worktrees/<workspace>`; the contract's optional `path` is
   root-relative and escapes are refused. There is no user-chosen arbitrary absolute directory, and
   the configured root is not a settings key (it is engine-owned).
6. **Removal is never forced.** A dirty or locked worktree stays on disk with a typed reason; there
   is no `--force` action in the engine or the UI.
7. **Prune removes administrative records only** (git's own `Removing worktrees/…: gitdir file points
to non-existent location`); it never deletes a directory that still exists.
8. **Status-bar create is create-then-checkout** (two commands, as the SCM's create does not switch).
   A checkout refusal after a successful create leaves the branch created; the note says so.
9. **Real WebView2/WKWebView keyboard/IME delivery and screen-reader runs remain `[NOT RUN]`**, as for
   the rest of the UI; Chromium and WebKit are the committed proxies. Playwright drives the bridge,
   not a real engine: the route behaviour is covered end to end by the engine tests, and the browser
   tests cover the panel's rendering of each shape.

## 7. Contract revision 32 (blessed)

- `contract/v1/VERSION`: `schema_revision=32`,
  `schema_digest=fnv1a128:b7c651cf3e04d573ec701f244e496b9d`; `codedon_api::SCHEMA_REVISION = 32`.
- `contract/v1/CHANGELOG.md`: the `## schema_revision 32` section (eleven additive routes,
  twenty-four types, eleven error codes, 302 templates, 677 cases; no existing type changed).
- `crates/api/tests/support/fixtures.rs`: twenty-four new fixtures (`GitTagsQuery`, `GitTagView`,
  `GitRemoteTagView`, `GitTagsResponse`, `GitTagCreateRequest/Response`,
  `GitTagDeleteRequest/Response`, `GitWorktreesQuery`, `GitWorktreeView`, `GitWorktreesResponse`,
  `GitWorktreeAddRequest/Response`, `GitWorktreeRemoveRequest/Response`,
  `GitWorktreePruneRequest/Response`, `GitSubmodulesQuery`, `GitSubmoduleStateView`,
  `GitSubmoduleView`, `GitSubmodulesResponse`, `GitSubmoduleActionView`,
  `GitSubmoduleActionRequest/Response`); `EXPECTED_CASE_COUNT` 653 → **677**; the
  `CapabilitiesView`/`StatusResponse` route counts 291 → **302**.
- `contract/v1/golden/*` and `contract/v1/schema.json` regenerated by the bless test.
- `crates/api/src/bindings.rs`: twenty-four projections and their golden round-trip assertions.
- `crates/engine/tests/core.rs`: the revision-32/302-route guard plus mounted tag/worktree/submodule
  route assertions.
- Shell: `apps/codedon/src-tauri` gains eleven proxies (`git_tags`, `git_tag_create`,
  `git_tag_delete`, `git_worktrees`, `git_worktree_add`, `git_worktree_remove`,
  `git_worktree_prune`, `git_submodules`, `git_submodule_init`, `git_submodule_update`,
  `git_submodule_sync`), registered commands and allowlist entries; `pnpm bindings:export`
  regenerated `apps/codedon/src/lib/api/generated/commands.json` and the TypeScript projections; `capabilities/main.json` grants the eleven new `allow-git-*` permissions (the build-time capability gate).
