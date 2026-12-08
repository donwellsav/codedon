# Parallel agents on git worktrees (schema revision 49)

Two agent sessions can run at once without sharing a checkout. The start form's **Isolation** choice
selects the backend:

| Isolation | Agent cwd | Apply |
|---|---|---|
| Staged copy (default) | `<data>/agent-stages/<id>/tree` | Engine copies changed files back |
| Git worktree | `<data>/agent-worktrees/<session>` on `codedon/agent/<session>` | Agent changes are committed on the branch and merged |

## Worktree lifecycle

1. `git worktree add -b codedon/agent/<session> <path> HEAD` from the trusted workspace.
2. The adapter runs in the worktree; `diff` reads `git status` in that checkout.
3. `apply`:
   - refuses if the target workspace has uncommitted user changes (`.codedon/` metadata is ignored);
   - commits the worktree changes with a codedon-agent identity and a message naming the session;
   - merges the branch with `--no-ff` into the workspace's current branch;
   - on a conflict, runs `git merge --abort`, returns `agent_merge_conflict` (409) with the
     conflicting paths, and leaves the worktree intact for review.
4. The worktree stays after a successful apply so the session can be inspected; closing the session
   removes the worktree and its branch. `discard` closes first (the adapter owns the checkout as cwd)
   then removes it.

Applying never force-overwrites a changed target and never leaves a half-finished merge. There is no
automatic push and no remote operation.

## Limits

- A workspace must be a git work tree; otherwise the start is refused and staged copy is the
  fallback.
- The merge goes into the branch checked out at apply time. The user is responsible for not being in
  the middle of an intended different operation; a dirty tree is refused.
- Staged sessions remain the compatibility path and do not participate in git merges.
- The conflict response is a typed 409; the UI shows the engine sentence. Interactive conflict
  resolution is not implemented.
