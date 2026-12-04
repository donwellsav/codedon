#import "lib.typ": *

#heading[Source control and merge]

codedon's SCM is a full working-copy surface over argv-only Git. It never shells out to a login shell,
never force-pushes and never guesses conflict resolutions. There are six surfaces inside the activity:
Changes, Merge, History, Blame, Remote, Tags, Worktrees and Submodules.

#shot("../evidence/parity/ide-scm.png", [SCM → Changes: branch/commit controls, staged and unstaged groups, diff and review actions.])

#heading(level: 2)[Changes]

The Changes tab shows `git status` and a diff for the selected path.

- *Staged changes* and *unstaged changes* are separate groups.
- Stage/unstage whole files or hunks.
- *Per-line staging* is supported for added/removed lines and ranges. Select with the line
  checkboxes or Shift+click; the action bar shows `N selected` and offers Stage, Unstage or Discard.
  The engine rebuilds a minimal patch (selected lines keep their sign; unselected changes become the
  target side) and applies it with `git apply --cached`/`-R`.
- *Discard* is destructive and requires confirmation. It is refused for binary/unsafe paths and
  stale hunks (the base SHA changed since the listing).
- The commit box commits the staged set with a message. The branch control switches or creates a
  branch; the status-bar branch menu is the same model.

Git operations are argv-only and use the workspace root. VCS internals and secret paths are refused
before Git runs. CRLF bytes are preserved by the diff parser; a no-trailing-newline partial selection
is refused rather than corrupting the file.

#heading(level: 2)[History]

#shot("../evidence/git-history/ide-scm-history.png", [History: lane graph, commit detail, changed files and read-only file view.])

History is a bounded structured `git log` with parent/ref/author/time/subject fields. The lane graph
is computed from parent edges; a merge shows its branches. Selecting a commit shows metadata, changed
files and a read-only file preview. Paging loads more rows; the response reports truncation rather
than pretending the log is complete.

#heading(level: 2)[Blame]

#shot("../evidence/git-history/ide-scm-blame.png", [Blame for the open file, with per-line author/time and commit detail.])

Blame runs `git blame --porcelain` on the open file at HEAD. Rows carry line, commit, author,
author time (UTC), summary and boundary flag. Clicking a row opens the commit detail/possible changed
files. The work-tree row is shown as not committed yet. The route accepts a revision, but the UI
currently follows the open file at HEAD.

#heading(level: 2)[Remote: fetch, pull and push]

#shot("../evidence/git-history/ide-scm-remote.png", [Remote tab: remotes/upstream and the gated network verbs.])

#shot("../evidence/git-remote-jobs/ide-scm-jobs.png", [A remote operation as a durable job with progress log, cancel, retry and a typed refusal plan.])

Fetch, pull and push are durable jobs, not blocking HTTP calls. The flow:

1. The engine preflights remote/upstream/detached state and known divergence.
2. It submits the exact Git argv to the durable job runner and returns the job.
3. Progress appears in the job log; cancel kills the process tree; retry re-runs the argv.
4. On settle, credentials are scrubbed from the log, the result is classified and `git.changed` is
   published.

Pull is `fetch + merge --ff-only`; push is `--porcelain --no-verify HEAD:<upstream>` and never forced.
Auth is whatever Git already has (credential helper/SSH agent). The engine sets
`GIT_TERMINAL_PROMPT=0` and never prompts or stores credentials. Typed refusals include
`git_no_remote`, `git_no_upstream`, `git_detached_head`, `git_auth_failed`, `git_diverged`,
`git_non_fast_forward` and `git_remote_rejected`.

#heading(level: 2)[Branches]

The branch menu lists local branches and remote-tracking branches with upstream and ahead/behind
counts. Create, rename and delete are available; checked-out bans and unmerged deletes are refused.
Set/unset upstream is an explicit action. Deleting a remote-tracking branch is local-only; no
server-side branch deletion is offered. Force delete is not available.

#shot("../evidence/git-remote-jobs/ide-scm-branches.png", [Branch management with checked-out/refusal state.])

#heading(level: 2)[Tags]

#shot("../evidence/git-tags-worktrees/ide-scm-tags.png", [Tags: local and remote views, annotated/lightweight creation, local delete.])

Tags can be listed locally with target/date/annotated/subject, and one remote's `ls-remote --tags` can
be viewed. Remote annotation is inferred only from the peeled ref; a remote tag date is not invented.
Create supports lightweight (no message) or annotated (`tag -a -m`) with a validated target; delete is
local-only. The target selector is currently HEAD in the UI.

#heading(level: 2)[Worktrees]

#shot("../evidence/git-tags-worktrees/ide-scm-worktrees.png", [Linked worktrees with head/branch/locked/current state.])

Worktrees list path, HEAD, branch/detached, bare, locked, prunable, main/current. Add creates a
linked worktree under a confined engine root (`<data>/worktrees/<ws>`), optionally with a new branch.
Remove refuses the current/main/locked/dirty worktree and never forces. Prune reaps stale
administrative records.

#heading(level: 2)[Submodules]

Submodules show path, URL, pinned commit, dirty state and availability. Without `.gitmodules` the
surface says unavailable. Init, update and sync are bounded argv-only operations; update checks out
the pinned commits and never fetches a remote tip or recurses. Git has no submodule `--ff-only`; the UI
names the safe checkout form instead of pretending.

#heading(level: 2)[Merge editor]

#shot("../evidence/merge-conflict/ide-merge.png", [Merge: Base/Ours/Theirs panes, per-region choices and an editable resolution.])

When a merge, rebase, cherry-pick or `git am` is in progress, the Merge tab lists conflicted files
with operation/status and opens a three-pane editor:

- Base / Ours / Theirs (missing sides are stated, not blank boxes);
- per-region *Accept ours / theirs / both / base*, Keep markers, or edit directly;
- *Save and mark resolved* writes through the file-save path and stages the file;
- *Continue* is disabled while conflicts remain; *Abort* is gated on the detected operation.

#shot("../evidence/merge-conflict/ide-merge-whole.png", [Whole-side resolution for binary/delete-modify/symlink/submodule conflicts.])

Binary conflicts show size/SHA-256 and *Keep our/their version* without decoding. Delete/modify and
add/delete conflicts offer keep-present-side or delete with confirmation. Symlinks preserve target
text, not the dereferenced file. Submodule gitlinks resolve index-only. Custom conflict-marker sizes
from `.gitattributes` are parsed; invalid/unsupported cases fall back to whole-file with a reason.
`git am` is detected/abortable/continuable with the same gating as merge/rebase.

#heading(level: 2)[Status-bar branch control]

#shot("../evidence/git-tags-worktrees/ide-statusbar-branch.png", [The status-bar branch control: branch, ahead/behind, dirty marker, keyboard menu.])

The status bar shows the checked-out branch, upstream drift and a dirty marker, refreshed on
`git.changed` and by a fallback timer. The menu switches branches and offers Create branch. It is the
same validation/model as SCM; only the placement differs.

#heading(level: 2)[SCM troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Stage is refused as stale], [The file changed since the diff listed; refresh the listing and retry. The base SHA is checked on purpose.],
  [Fetch/push fails with auth], [Git's own credential helper/SSH agent is used; configure it outside codedon. The job log has the classified reason.],
  [Push says diverged], [Pull/fetch and reconcile; codedon never force-pushes.],
  [Merge Continue disabled], [Conflicts remain; resolve/stage each file. The count is shown.],
  [Binary conflict has no editor], [Use Keep our/their version; codedon does not decode binary data.],
  [Tag delete absent for remote], [Only local tags are deleted; remote deletion is not offered.],
  [Worktree remove refused], [Current/main/locked/dirty worktrees are protected; clean or switch branches first.],
  [Submodule update says checkout], [Git has no `--ff-only` for submodules; update checks out the pin without fetching a remote tip.],
)
