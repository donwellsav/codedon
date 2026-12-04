# gaps-merge-remaining — the merge editor's remaining conflict cases

_Gap phase merge-remaining, 2026-12-04. Head `c220082` plus the uncommitted tree. App feature only;
no release claim, no commit._

The revision-33 merge/conflict editor (`docs/gaps-merge-conflict.md`) resolved text conflicts and
deliberately refused everything else: a binary conflict, a symlink, a submodule gitlink, a
delete/modify or add/delete conflict with a missing side, a custom `conflict-marker-size` and a
`git am` stop were all "resolve it in the terminal". This phase closes those cases in one additive
`/v1/git` revision (**34**): a whole-side action route over the same argv-only
`codedon-core::git`, marker-size detection through `git check-attr`, non-decoding side metadata, and
`git am` under the same gating as merge/rebase/cherry-pick.

## 1. New route: `POST /v1/git/conflict/action`

| request | engine work | typed refusals |
| --- | --- | --- |
| `{workspace, path, action: keep_ours \| keep_theirs \| delete, confirm}` | re-read the unmerged stages; `keep_*` = `git checkout --ours\|--theirs -- <path>` then the ordinary `git add`; `delete` = `git rm -f -- <path>`; a submodule gitlink uses `git update-index --add --cacheinfo 160000,<oid>,<path>` (never a checkout) | `invalid_request` (no `confirm`, 400), `git_not_conflicted` (409), `git_conflict_unsupported` (the requested side has no stage, 422), `workspace_not_trusted` (409), git's own failure |

The response is `GitConflictActionResponse { workspace, path, action, staged, deleted, remaining }`.
After the action the engine re-reads the index and refuses if the path still has unmerged stages; a
"success" that did not resolve anything is never claimed. Every mutation is audited
(`git.conflict.action`) and publishes `git.changed`.

## 2. Non-decoding conflict data

`GET /v1/git/conflict` now answers for the cases it used to refuse with 415/422, and it still never
decodes lossily or dereferences anything:

- **binary / non-UTF-8** — the loaded side/copy is `binary: true`, `readable: false`, `text: ""`,
  with its `bytes` and SHA-256 `digest`; the UI shows size/mode/digest and offers the whole-side
  actions. No text is invented.
- **above the read caps** — a side over 512 KiB or beyond the 1 MiB read budget is `readable: false`
  with a stated `note`; the work-tree copy over the cap is streamed for its SHA-256 without loading
  it as text. The whole-side actions stay possible.
- **symlink** (`mode 120000`) — each present stage is returned as its target text (`target`), and the
  work-tree copy is **not read** (the link is never dereferenced); the UI shows `symbolic link →
  target` panes.
- **submodule gitlink** (`mode 160000`) — reported by object id with no blob read; keeping a side
  rewrites the index to that commit and does not check the submodule out behind the user's back.
- `GitConflictSideView` gains `mode`, `readable`, `binary`, `digest?`, `target?`;
  `GitConflictWorktreeView` gains `readable`, `binary`.

## 3. Custom conflict markers (`.gitattributes`)

The marker format is read from git itself, never guessed: `git check-attr -z merge
conflict-marker-size -- <path>` (which includes nested attribute files and a configured custom
driver name). `GitConflictDataResponse` gains `marker_size`, `marker_attribute?`,
`merge_attribute?`, `marker_note?` and `note?`.

- a valid `conflict-marker-size` in `1..=1024` is parsed with **exactly** that many marker
  characters (`<<<<<<<<`, `||||||||`, `========`, `>>>>>>>>`), including the diff3 base block; a
  seven-character file under an eight-character attribute has **no** regions (never a false parse);
- an invalid/zero/negative attribute falls back to git's default seven — git itself warns
  (`invalid marker-size`) and writes seven — with a stated `marker_note`;
- an attribute above the 1024-character parser cap is not scanned: whole-file mode with a stated
  reason;
- a custom `merge=<driver>` attribute that leaves no markers (a failing custom driver) is a
  whole-file conflict with a named reason;
- a file with no markers remains an honest whole-file conflict for the editor (delete/modify,
  add/delete, custom driver).

## 4. `git am`

`GitConflictOperationView` gains `am`, detected from `rebase-apply/applying` (a rebase using the
apply backend keeps its `rebasing` marker, so the two are distinguished by git's own state). Abort
is `git am --abort`; continue is `-c core.editor=true git am --continue`. Both go through the same
checks as revision 33: the operation is re-detected and a mismatch/no-operation is a typed 409, trust
is required, and every unmerged path must be resolved first (`git_conflict_unresolved` naming the
count). A plain `git am` (without `-3`) that stops because the patch does not apply leaves no
conflicted index; the surface can still Continue (or Abort) it, and a continue that does not finish
reports git's own typed failure — the engine never claims a patch was applied when it was not.

## 5. The Merge surface (whole-side cases)

`components/scm/ScmMerge.tsx` keeps the three read-only panes and the region editor, and adds:

- a **whole-side action group** — Keep our version / Keep their version / Delete path — with a
  disabled action's reason inline (`this conflict has no ours stage to keep`); every action opens a
  typed **confirmation dialog** that names the path, code and kind, shows the kept side's mode, size
  and SHA-256, and states that **no content is decoded** (or, for delete, that `git rm` stages the
  removal and it cannot be undone from codedon);
- binary/symlink/submodule/side panes with explicit `(binary: 4 B · sha256 …)`, `symbolic link →
  target`, `(submodule gitlink → oid)` and `(not read: …)` wording; the text editor and Save are
  absent for those conflicts with the stated reason, so the only offered route is the honest one;
- the custom marker size on the file meta line (`1 × 8 characters`), the
  `conflict-marker-size`/`merge` attributes and the engine's fallback `marker_note` in a read note;
- `am` in the operation summary (`git am in progress`) and in the abort/continue labels and notes
  ("Abort git am", "Aborted git am.", "Continued git am; it finished."), through
  `conflictOperationPhrase` so the sentence stays grammatical;
- keyboard operation and axe-clean markup throughout (React Aria `Button`/`Dialog`/`Modal`); the
  whole-side confirmation traps and restores focus exactly like the abort/discard dialogs.

Derived strings stay in `lib/scm/model.ts` (`conflictActionChoices`, `conflictActionConfirmation`,
`conflictActionNote`, `conflictTextEditable`, `conflictTextRefusal`, `conflictSideMeta`,
`conflictMarkerNoteText`, `conflictMarkersRemain(text, markerSize)`, …), unit-tested without React.

## 6. Tests and evidence

- **Core** (`cargo test -p codedon-core --lib git::`): **50 passed** (was 45) — five new tests over
  real temporary repositories: binary data + a whole-side keep; a delete/modify keep/delete matrix
  plus index-plumbing `AU`/`UA`/`DD` states and the missing-side refusal; a real symlink conflict
  built with index plumbing (targets, no work-tree read, mode 120000 preserved by the kept side); a
  real gitlink conflict (index-only resolution, mode 160000); custom marker sizes 3/8,
  invalid="bogus", a failing custom merge driver, and parser refusals; a real `git am -3` abort and
  continue. The existing marker-parser and text-merge tests stay green.
- **Engine** (`cargo test -p codedond --test git`): **31 passed** (was 28) — three new route tests
  over the real binary and real repositories: the action route (no-confirm 400, keep-theirs binary
  bytes, delete, `AU`/`UA` keep + absent-side 422, `DD` delete, untrusted 409); symlink data +
  keep-theirs and a custom-marker data + resolve; `git am` detection/mismatch abort/abort and the
  unresolved-continue → keep-theirs → continue flow (the patch commit is applied).
- **Engine core** (`cargo test -p codedond --test core`): **10 passed**, including the
  revision-34/308-route guard and the new route's mounted 400.
- **Contract** (`cargo test -p codedon-api --test contract`): **8 passed / 1 ignored** — revision
  **34**, **698 golden cases** (695 + 3), **308 route templates** (307 + 1), digest
  `fnv1a128:2f73023a7d4a4e56688ba48066977793`.
- **Web** (`pnpm exec vitest run src/lib/scm/__tests__/model.test.ts`): **47 passed** (the
  merge-conflict describe now has 7 tests: labels/operations incl. `am`, rows/summaries, whole-side
  choices/confirmations/notes, binary/symlink/submodule/unread panes, custom marker naming and
  fallback, UTF-16 composition, and the save/marker guard).
- **Browser** (`pnpm exec playwright test gaps.merge-conflict.spec.ts`): **7 tests in Chromium and
  WebKit (14/14)** — three-way panes + per-region keyboard composition + the unsaved guard + save;
  the whole-side binary/delete-modify/submodule flows with the typed confirmation dialogs and the
  recorded `git_conflict_action {path, action, confirm:true}`; the symlink target panes; the custom
  8-character marker parse; `git am` abort and continue; Continue with no conflicts left; the typed
  no-operation state. axe (wcag2a/aa) 0 in both browsers.
- **Captures**: `docs/evidence/merge-conflict/ide-merge.png` refreshed (the whole-side action group
  and the marker meta are in the surface) and `docs/evidence/merge-conflict/ide-merge-whole.png`
  added (the submodule gitlink panes and the whole-side actions).

## 7. Contract revision 34 (blessed)

- `contract/v1/VERSION`: `schema_revision=34`,
  `schema_digest=fnv1a128:2f73023a7d4a4e56688ba48066977793`; `codedon_api::SCHEMA_REVISION = 34`.
- `contract/v1/CHANGELOG.md`: the `## schema_revision 34` section (one additive route, three new
  types, six new fields, the `am` operation value, 308 templates, 698 cases; nothing removed or
  retyped).
- `crates/api/tests/support/fixtures.rs`: the three new fixtures
  (`GitConflictActionView`/`Request`/`Response`), the changed conflict fixtures (new side/worktree
  fields, marker fields, `am`), `EXPECTED_CASE_COUNT` 695 → **698**, and the route counts 307 → 308
  in `CapabilitiesView`/`StatusResponse`; the bless test regenerated `contract/v1/golden/*` and
  `schema.json`.
- `crates/api/src/bindings.rs`: the three projections and their golden round-trip assertions.
- `crates/engine/tests/core.rs`: revision-34/308-route guard plus the new mounted route.
- Shell: `apps/codedon/src-tauri` gains the `git_conflict_action` proxy, its registered command,
  allowlist entry and `allow-git-conflict-action` capability; the regenerated TypeScript projections
  and `commands.json` come from `pnpm bindings:export`.
- Docs: this file and the `docs/PARITY-GAPS.md` update block.

## 8. Verification commands (this tree, uncommitted; all run and green)

```
cargo fmt --all --check                                  exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo test --workspace --locked --no-fail-fast -j 2      exit 0 (1703 passed / 107 targets)
cargo test -p codedon-core --lib git::                   50 passed
cargo test -p codedond --test git                        31 passed
cargo test -p codedond --test core                       10 passed
cargo test -p codedon-api --test contract                8 passed / 1 ignored
cargo deny check                                         advisories/bans/licenses/sources ok
python tools/check_dag.py --cargo <cargo>                 PASSED (19 crates)
python tools/gen_third_party.py --check --cargo <cargo>   PASSED
pwsh -File tools/check-licence-gate.ps1 -Cargo <cargo>    PASSED (AGPL fixture rejected)
python tools/check_versions.py                           versions in sync
apps/codedon/src-tauri: cargo test --lib --features custom-protocol -- --test-threads=1
                                                         193 passed
apps/codedon/src-tauri: cargo test --test bindings --features custom-protocol
                                                         4 passed
apps/codedon: pnpm bindings:export (x2, idempotent)      no file changed on the second run
apps/codedon: pnpm typecheck; pnpm lint; pnpm fmt:check; pnpm build   exit 0
apps/codedon: pnpm test                                  578 passed
apps/codedon: pnpm exec playwright test                  456 passed / 74 skipped / 2 flaky (webkit
                                                         keymap + library, green on retry)
apps/codedon: pnpm exec playwright test gaps.merge-conflict.spec.ts
                                                         14 passed (2 projects)
```

**Contract bless**: `cargo test -p codedon-api --test contract -- --ignored bless_contract
--nocapture` (the only command that writes `contract/v1/golden/*` and `schema.json`).

> The shell's 193 lib tests and the full Playwright suite were re-run after the concurrent
> `gap-terminal-cli` phase's uncommitted files settled; the counts above are that final tree.

## 9. Honest remainder

1. **Whole-side resolution is a choice, not an editor.** A binary/symlink/submodule conflict can only
   keep a stage or be deleted; the engine never renders a binary diff and never follows a symlink.
2. **Large sides are not loaded.** Above the 512 KiB side / 1 MiB read budget the surface shows size
   and digest but no text; a delete-modify file above the cap can still be kept whole. A resolution
   composed in the text editor stays capped by the ordinary 1 MiB file-write route.
3. **The work-tree copy of a symlink is never read**, so the surface does not show what the link
   currently points at on disk; the stages' targets are shown instead.
4. **A submodule keep does not update the submodule checkout.** It writes the gitlink into the index
   (mode 160000); fetching/checking out the submodule remains a `git submodule update` in the
   terminal. A submodule **delete** is attempted with `git rm -f` and git's own refusal is surfaced
   if it cannot remove the directory.
5. **Marker sizes above 1024 characters are not scanned** (whole-file mode with a stated reason),
   and an invalid attribute trusts git's own default-seven fallback with a stated note.
6. **`git am --skip` is not exposed.** Detect/abort/continue are; skipping a patch is a terminal
   action. Continuing/skipping a rebase that stops again is still the same
   `git_conflict_unresolved` shape as revision 33.
7. **`git am` with an interactive patch queue (`-i`) is not claimed**; detection is git's
   `rebase-apply/applying` state whatever started it.
8. **Real WebView2/WKWebView keyboard/IME delivery and screen-reader runs remain `[NOT RUN]`**, as
   for the rest of the UI; Chromium and WebKit are the committed proxies.
