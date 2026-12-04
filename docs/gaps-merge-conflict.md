# gaps-merge-conflict — the three-way merge/conflict editor

_Gap phase merge-conflict editor, 2026-12-04. Head `7065e58`. App feature only; no release claim,
no commit._

The SCM panel could review, stage and commit changes, but a merge/rebase/cherry-pick that stopped on
a conflict left the user with raw marker files and no way to resolve them in the product: the old
captures and the audit's Matrix A named the reference product's merge conflict surface, and the
repository had **no conflict route at all** (`git status` reported an `unmerged` row, and the SCM
view refused the file as un-actionable). This phase closes it in one additive `/v1/git` revision
(**33**): five routes over the engine's argv-only `codedon-core::git`, a new Merge surface with
three-way panes and per-region resolution, and the abort/continue helpers.

## 1. Routes

| route | git argv / reads | typed refusals |
| --- | --- | --- |
| `GET /v1/git/conflicts` | `git status --porcelain=v2 -z` (the unmerged rows) + `git ls-files -u -z` (the stages) + git's state markers | git's own failure |
| `GET /v1/git/conflict` | the per-file unmerged stages + `git cat-file -s`/`git cat-file blob :<stage>:<path>` per present stage + the work-tree copy | `binary_file` (NUL/non-UTF-8, 415), `git_conflict_too_large` (413), `git_conflict_unsupported` (symlink/submodule, 422), `git_conflict_markers` (malformed/nested markers, 422), `git_not_conflicted` (409) |
| `POST /v1/git/conflict/resolve` | the ordinary conditional file write (`base_sha256` + `confirm`, through the same files/write path as `PUT /v1/files/write`), then `git add -- <path>` | `invalid_request` (no `confirm`, 400), `git_stale` (409, `expected`/`current`), `binary_file`, `git_conflict_too_large`, `git_not_conflicted`, `git_conflict_unsupported` |
| `POST /v1/git/conflicts/abort` | exactly `git merge --abort`, `git rebase --abort` or `git cherry-pick --abort` | `git_operation_mismatch` (409), `git_no_operation` (409) |
| `POST /v1/git/conflicts/continue` | `-c core.editor=true merge|rebase|cherry-pick --continue` | `git_conflict_unresolved` (409), `git_no_operation` (409) |

All mutations need the workspace's trust and are audited (`git.conflict.resolve|abort|continue`);
every successful mutation publishes `git.changed` (the SCM panel's refresh signal). Reads need only a
registered workspace, like the rest of the `/v1/git` reads. There is **no shell**: every invocation
is an argument vector.

## 2. Detection: status, stages and the in-progress operation

The listing is `git status --porcelain=v2`'s unmerged rows (the requirement's "detect from
`git status`") joined with `git ls-files -u` for the index stages. The status pair is mapped to the
closed wire vocabulary: `both_modified` (`UU`), `both_added` (`AA`), `deleted_by_us` (`DU`),
`deleted_by_them` (`UD`), `added_by_us` (`AU`), `added_by_them` (`UA`), `both_deleted` (`DD`), and
`unknown` (a code this build does not know — reported, never guessed). The stage modes classify the
path (`text` / `symlink` / `submodule` / `unknown`); the editor only edits text.

The operation is detected from git's own state markers, never from a message: `rebase-merge/` (or
`rebase-apply/` with its `rebasing` marker — a plain `git am` is **not** claimed, because this engine
does not own `git am --abort`), then `MERGE_HEAD`, then `CHERRY_PICK_HEAD`. A detached HEAD is not an
operation; a conflict list with no operation is possible only if git's state changed underneath the
read, and the surface says so.

## 3. The conflict data: stage blobs, the work-tree copy, regions

`GET /v1/git/conflict` returns the present stage blobs (stage 1 base, 2 ours, 3 theirs — the
`git cat-file -s` size probe refuses before a blob is read past the cap), the decoded work-tree copy
with its SHA-256, and the regions parsed from the copy's standard markers.

**The marker parser is strict, and it never guesses.** It accepts exactly the seven-character
markers (`<<<<<<<`, the optional diff3 `|||||||`, `=======`, `>>>>>>>`) followed by end-of-line,
space or tab; eight marker characters are ordinary text (a custom `--conflict-marker-size` file is a
whole-file conflict, not a guess). Outside a region only `<<<<<<<` is special, so an equals-sign line
in ordinary text stays content. Inside a region: a nested `<<<<<<<`, a `>>>>>>>` before any
`=======`, a second `=======`, a `|||||||` out of order, or an unterminated block is a typed
`git_conflict_markers` (422) naming the line. A block over the region cap is
`git_conflict_too_large`. A file with no markers at all is an honest **whole-file** conflict (a
delete/modify or add-only conflict): the surface states there are no regions and only offers the
editor, not an invented hunk list.

The parser preserves bytes exactly: **CRLF**, legacy **CR**, mixed terminators, a UTF-8 **BOM** (left
in the returned text as `U+FEFF`, so a splice keeps it) and a **missing trailing newline** are
reported and round-trip through a save. Region offsets are **UTF-16 code units** into the work-tree
text — the unit JavaScript's `String.prototype.slice` uses — so the UI splices ours/theirs/both
without re-encoding a terminator. The UTF-8 text requirement is stated: a UTF-16 file or invalid
UTF-8 is a typed `binary_file` refusal (415), and there is a 512 KiB per-side / 1 MiB total cap.

## 4. Resolution, abort and continue

`POST /v1/git/conflict/resolve` requires `confirm: true` and the work-tree copy's digest as
`base_sha256`; the digest is re-checked through the same conditional write that writes the bytes (a
TOCTOU-safe check under the workspace write lock), so a copy that changed since the layout is a
typed `git_stale` and **nothing is written**. The text is written as UTF-8 through the ordinary file
write (trust, the secret policy and the 1 MiB write cap still apply), then `git add -- <path>`
clears the unmerged stages. The response reports the written digest, `staged: true` and the
conflicted-path count afterwards, so the UI can enable Continue when it reaches zero.

Abort is deliberately narrow: the engine re-detects the operation and refuses (`git_operation_mismatch`,
409) unless the request names the operation actually in progress, and refuses when none exists
(`git_no_operation`, 409). Continue is refused while any path is still unmerged
(`git_conflict_unresolved`, 409 with the count), and it runs with the editor disabled
(`-c core.editor=true`), so a daemon request never blocks on an interactive editor; a rebase that
stops again on its next commit is reported honestly with `next_operation` and the new `remaining`
count, and the next step's conflict is the same typed `git_conflict_unresolved` (never claimed as a
successful continue).

## 5. The Merge surface

`components/scm/ScmMerge.tsx` (new, mounted as the SCM panel's **Merge** tab, next to Changes /
History / Blame / Remote / Worktrees):

- the operation summary (`merge`/`rebase`/`cherry-pick in progress`, the conflicted-file count, the
  truncation note), the conflicted-file list with each row's status pair and its non-editable reason,
  and Refresh / Continue / Abort buttons;
- the selected file's **three read-only panes** (Base / Ours / Theirs; a missing stage says so), one
  row per parsed region with **Accept ours / theirs / both / base** (base only for a diff3 file) and
  **Keep markers**, immediately composing the editable resolution buffer from the engine's UTF-16
  offsets;
- an editable resolution, **Save and mark resolved** (disabled while the buffer still contains a
  start marker or is empty, with the reason named), and the typed note/error live regions;
- the **unsaved-resolution guard**: selecting another conflicted file with a dirty buffer opens a
  focus-trapped dialog (Keep editing / Discard changes); Escape dismisses it and keeps the buffer;
- the abort confirmation dialog, and Continue disabled with a stated reason until no conflict
  remains;
- keyboard operation throughout (React Aria `Button`/`Dialog`/`Modal`/`TextArea`): Tab reaches every
  control, Enter/Space activates it, Escape closes a dialog, focus is trapped in and restored from
  the modal, and the notes are `role="status"`/`role="alert"`.

Derived strings live in `lib/scm/model.ts` (`conflictRows`, `conflictSummary`, `conflictCodeLabel`,
`composeConflictResolution`, `conflictSaveRefusal`, `conflictContinueRefusal`, …) and are unit-tested
without React; the component paints them.

## 6. Tests and evidence

- **Core** (`cargo test -p codedon-core --lib git::`): **45 passed** (was 40) — five new tests over
  real temporary repositories: marker parsing (LF, diff3 base, CRLF, no trailing newline, BOM,
  UTF-16 offsets, malformed/nested refusals, eight-character markers as content); listing + stage-blob
  data of a real merge (`base`/`ours`/`theirs` texts, one region); cherry-pick mismatch/no-op aborts
  and a rebase abort + unresolved-continue refusal; a resolved-and-continued merge; binary refusal; a
  >512 KiB oversize refusal; and a real delete/modify conflict (missing side `None`, no regions).
- **Engine** (`cargo test -p codedond --test git`): **28 passed** (was 25) — three new route tests
  through the HTTP routes against the real binary and real repositories — listing/data/resolve
  (no-confirm 400, stale 409, conditional write + stage, remaining count, continue, no-operation
  refusal), abort matrix (wrong-operation 409, matching abort, rebase abort, repeated abort,
  untrusted resolve 409), and the typed data refusals (`binary_file` 415, malformed markers 422,
  `git_not_conflicted` 409, escaping path). The HTTP-layer suite also adds the five routes to the
  contract-table guard.
- **Contract** (`cargo test -p codedon-api --test contract`): **8 passed / 1 ignored** — revision
  **33**, **695 golden cases** (677 + 18), **307 route templates** (302 + 5), digest
  `fnv1a128:a6a9038a3aef768c01695a77afa97314`; `crates/engine/tests/core.rs` asserts the 307-route
  table, revision 33 and the five mounted routes.
- **Web** (`pnpm test`): **571 passed** (the SCM view-model suite adds 4 tests for the conflict
  helpers — labels and refusal reasons, rows/summary/continue gate, the UTF-16 splice with
  ours/theirs/both/base and the out-of-range guard, and the save/marker/note rules); `pnpm
  typecheck`, `pnpm lint`, `pnpm fmt:check` and `pnpm build` pass.
- **Browser** (`pnpm exec playwright test gaps.merge-conflict.spec.ts`): **4 tests in Chromium and
  WebKit (8/8)** — three-way panes + per-region keyboard composition + the unsaved guard + save
  (the captured `git_conflict_resolve` carries `confirm: true` and the work-tree digest) + the
  typed symlink refusal; Continue with no conflicts left; the confirmed abort naming the operation;
  and the typed empty state with no operation. axe (wcag2a/aa) 0 in both browsers. The existing SCM
  specs were re-run (the surface count assertion is now six tabs, `gaps.git-history.spec.ts`) and
  the parity `ide-scm.{png,aria.txt}` capture was refreshed with the Merge tab.
- **Capture**: `docs/evidence/merge-conflict/ide-merge.png` (Chromium = the WebView2 proxy,
  production bundle; the three panes, the region row and the composed resolution).
- **Rust workspace**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked
  -- -D warnings`, `cargo test --workspace --locked --no-fail-fast` (exit 0, every target green),
  `cargo deny check`, `tools/check_dag.py`, `tools/gen_third_party.py --check`,
  `tools/check-licence-gate.ps1` and `tools/check_versions.py` pass. Shell: `--lib` is **190/190**
  (single-threaded; the default parallel run intermittently flakes one pre-existing in-process-PTY
  timing test, which passes in isolation and single-threaded — test-infrastructure timing, not a
  regression), `--test bindings` is **4/4** (allowlist, capability and committed command registry
  current), and `pnpm bindings:export` is idempotent (a second export changed no file).

## 7. Contract revision 33 (blessed)

- `contract/v1/VERSION`: `schema_revision=33`,
  `schema_digest=fnv1a128:a6a9038a3aef768c01695a77afa97314`; `codedon_api::SCHEMA_REVISION = 33`.
- `contract/v1/CHANGELOG.md`: the `## schema_revision 33` section (five additive routes, eighteen
  types, seven error codes, 307 templates, 695 cases; no existing type changed).
- `crates/api/tests/support/fixtures.rs`: eighteen new fixtures (`GitConflictOperationView`,
  `GitConflictCodeView`, `GitConflictKindView`, `GitConflictEolView`, `GitConflictsQuery`,
  `GitConflictFileView`, `GitConflictsResponse`, `GitConflictDataQuery`, `GitConflictSideView`,
  `GitConflictWorktreeView`, `GitConflictRegionView`, `GitConflictDataResponse`,
  `GitConflictResolveRequest/Response`, `GitConflictAbortRequest/Response`,
  `GitConflictContinueRequest/Response`); `EXPECTED_CASE_COUNT` 677 → **695**; the
  `CapabilitiesView`/`StatusResponse` route counts 302 → **307**.
- `contract/v1/golden/*` and `contract/v1/schema.json` regenerated by the bless test.
- `crates/api/src/bindings.rs`: eighteen projections and their golden round-trip assertions.
- `crates/engine/tests/core.rs`: the revision-33/307-route guard plus the five mounted-route checks.
- Shell: `apps/codedon/src-tauri` gains five proxies (`git_conflicts`, `git_conflict`,
  `git_conflict_resolve`, `git_conflict_abort`, `git_conflict_continue`), registered commands and
  allowlist entries; `pnpm bindings:export` regenerated the eighteen TypeScript projections and
  `commands.json`; `capabilities/main.json` grants the five `allow-git-conflict*` permissions.
- Docs: this file, `docs/PARITY-GAPS.md` (the update block), and the SCM surface count in the
  changelog section.

## 8. Verification commands (this tree, uncommitted; all run and green)

```
cargo fmt --all --check                                  exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo test --workspace --locked --no-fail-fast -j 2      exit 0 (every target green)
cargo test -p codedon-core --lib git::                   45 passed
cargo test -p codedond --test git                        28 passed
cargo test -p codedon-api --test contract                8 passed / 1 ignored
cargo deny check                                         advisories/bans/licenses/sources ok
python tools/check_dag.py --cargo <cargo>                 PASSED (19 crates)
python tools/gen_third_party.py --check --cargo <cargo>   PASSED
pwsh -File tools/check-licence-gate.ps1 -Cargo <cargo>    PASSED (AGPL fixture rejected)
python tools/check_versions.py                           versions in sync
apps/codedon/src-tauri: cargo test --lib --features custom-protocol -- --test-threads=1
                                                         190 passed
apps/codedon/src-tauri: cargo test --test bindings --features custom-protocol
                                                         4 passed
apps/codedon: pnpm bindings:export (x2, idempotent)      no file changed on the second run
apps/codedon: pnpm typecheck; pnpm lint; pnpm fmt:check; pnpm build   exit 0
apps/codedon: pnpm test                                  571 passed
apps/codedon: pnpm exec playwright test gaps.merge-conflict.spec.ts   8 passed (2 projects)
apps/codedon: pnpm exec playwright test scm.spec.ts gaps.scm-lines.spec.ts
              gaps.git-history.spec.ts gaps.git-tags-worktrees.spec.ts
              gaps.git-remote-jobs.spec.ts                green (surface count 5 → 6)
```

**Contract bless**: `cargo test -p codedon-api --test contract -- --ignored bless_contract
--nocapture` (the only command that writes `contract/v1/golden/*` and `schema.json`).

## 9. Honest remainder

> **Superseded in part (2026-12-04, schema revision 34):** items 1–5 below are closed by
> `docs/gaps-merge-remaining.md` (binary/symlink/submodule whole-side choices, delete/modify and
> add/delete deletion, custom `conflict-marker-size`, and `git am`). The items that remain limits are
> recorded there in its §9.

1. **Text conflicts only.** A symlink (`120000`), submodule gitlink (`160000`), binary, non-UTF-8 or
   oversize conflict is a typed refusal, and the surface names it; these are resolved in the
   terminal. The editor never decodes lossily and never invents a region list.
2. **Whole-file resolution for a missing side.** A delete/modify conflict has no marker regions; the
   editor can write the file and stage it, but it has no "delete this path" action (`git rm` is not
   exposed), and a `DD` conflict has no work-tree copy to edit at all. The surface states the missing
   copy; deleting/removing stays in the terminal.
3. **Marker format is git's standard seven characters.** A file written with a custom
   `--conflict-marker-size` is reported as having no markers (whole-file mode), never guessed at.
4. **Nested markers are refused, not resolved.** A copy containing nested conflict blocks (from a
   previous unresolved merge) is a typed `git_conflict_markers` refusal that names the line; the
   terminal is the way out. Choosing a side of an ambiguous nested structure would be a guess.
5. **`git am` is not claimed.** Detection covers merge, rebase (`merge` and `apply` backends) and
   cherry-pick; a `git am` conflict has no abort/continue here (the engine does not own
   `git am --abort`), and the surface shows no operation.
6. **Continue is editor-suppressed, not message-editing.** `-c core.editor=true` keeps the recorded
   `MERGE_MSG`/commit message; the UI does not edit a merge/cherry-pick message before continuing.
7. **Real WebView2/WKWebView keyboard/IME delivery and screen-reader runs remain `[NOT RUN]`**, as
   for the rest of the UI; Chromium and WebKit are the committed proxies and Playwright drives the
   bridge, not the engine (the route behaviour is covered end-to-end by the engine tests, and the
   browser tests cover the surface's rendering and keyboard rules).
8. **Resolve text is capped at the ordinary 1 MiB file-write cap** (and a conflict side at 512 KiB),
   so a very large conflicted file is a typed refusal here rather than a partially read resolution.
