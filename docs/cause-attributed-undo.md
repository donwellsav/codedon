# Cause-attributed undo

*Schema revision 38.*

Every **direct** agent prompt captures a bounded checkpoint of the session cwd before the adapter is
sent the prompt. The checkpoint is stored under the engine data directory, never inside the
workspace. `GET /v1/agents/sessions/{id}/turns/{turn}/checkpoint` previews the diff and `POST
.../checkpoint/undo` restores it after `confirm:true`.

## What it covers

- Files present before the turn and overwritten or deleted afterwards are restored byte-for-byte.
- Shell edits, subagent edits and adapter file writes are in the same cwd, so they are covered by
  the same checkpoint.
- Files created during the turn are **reported and kept by default**. The dialog offers an explicit
  opt-in to remove exactly those created paths; the engine ignores any path the preview did not list,
  so undo cannot become arbitrary deletion.

## Honest limits

- Captured when a turn actually starts, whether the prompt was direct or drained from the queue.
- Caps: a 2-second capture budget, 2,000 files, 64 MiB total, 4 MiB per file. `.git`, `target`, `node_modules`, `.venv`,
  `__pycache__`, `.next`, `.svelte-kit`, `.gradle`, symlinks, special files and anything past a cap
  are skipped and reported; hitting the time budget sets `truncated`.
- Files the core secret classifier flags by path or content are **never copied** into the engine data
  directory; they are counted as skipped.
- Retention keeps the newest **5 turns per session** and **20 sessions**; older checkpoints are
  removed when the next turn is captured.
- A stale turn or a session cwd that moved has no checkpoint; the route returns `available:false`.
- Restore is refused while a turn is active (409); the dialog disables the action until the session is idle.
- The preview is the checkpoint's file set. It is not a Git commit and does not rewrite history.
- Restore validates every manifest path and refuses traversal (`..`, absolute paths) **and any
  symlinked ancestor**, so neither a tampered checkpoint nor a turn-created symlink can write outside
  the session cwd.

The Evidence tab's **Preview undo** dialog lists changed/deleted paths with `+insertions / −deletions`
line counts, offers an explicit "also remove created files" checkbox, and restores only after a second
explicit action. The **Turn history** list exposes a Preview undo button for each retained turn, not
only the latest.
