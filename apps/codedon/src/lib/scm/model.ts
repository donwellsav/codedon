/**
 * The SCM panel's pure view-model (phase B8.1).
 *
 * Everything the panel *decides* lives here, so it can be tested without React, IPC or a DOM
 * (research §10.1/§10.2): the status grouping and glyphs, the hunk action table, the keyboard
 * mapping (`S`/`U`/`D`), the commit-box gate, branch-name validation, the unified-diff line
 * numbers, the attribution label (always marked heuristic) and the "every decision refetches"
 * rules. The components render these values and never re-derive them.
 *
 * The wire types are the generated bindings; this module only adds derived presentation state.
 */
import type { GitAttributionConfidenceView } from "../api/generated/GitAttributionConfidenceView";
import type { GitBranchView } from "../api/generated/GitBranchView";
import type { GitBranchesResponse } from "../api/generated/GitBranchesResponse";
import type { GitCommitView } from "../api/generated/GitCommitView";
import type { GitDiffResponse } from "../api/generated/GitDiffResponse";
import type { GitFileStatusView } from "../api/generated/GitFileStatusView";
import type { GitHunkDecisionView } from "../api/generated/GitHunkDecisionView";
import type { GitHunkFileView } from "../api/generated/GitHunkFileView";
import type { GitHunkLineView } from "../api/generated/GitHunkLineView";
import type { GitHunkView } from "../api/generated/GitHunkView";
import type { GitHunksResponse } from "../api/generated/GitHunksResponse";
import type { GitStatusFileView } from "../api/generated/GitStatusFileView";
import type { GitStatusResponse } from "../api/generated/GitStatusResponse";

/** The commit-message cap (the engine refuses above this). */
export const COMMIT_MESSAGE_MAX_CHARS = 20_000;
/** The hunk listing's caps, echoed from the engine so the panel can report what it did not receive. */
export const HUNK_LIMITS = { files: 500, hunks: 2_000, patchBytes: 524_288 } as const;

/** One changed-file row as the panel paints it. */
export interface ScmFileRow {
  /** Stable key: side + path (a path can appear on both sides). */
  key: string;
  /** The repository-relative path. */
  path: string;
  /** The old path for a rename/copy. */
  oldPath: string | null;
  /** The engine's normalised status. */
  status: GitFileStatusView;
  /** True for the index side. */
  staged: boolean;
  /** The single-letter glyph the file list shows. */
  glyph: string;
  /** The human status word (`modified`, `untracked`, …). */
  label: string;
}

/** The three groups the changes list paints. */
export interface ChangedGroups {
  /** Index-side rows, sorted by path. */
  staged: ScmFileRow[];
  /** Work-tree rows that are not untracked, sorted by path. */
  changes: ScmFileRow[];
  /** Untracked rows, sorted by path. */
  untracked: ScmFileRow[];
  /** The header counts. */
  counts: { staged: number; changes: number; untracked: number };
}

const STATUS_GLYPHS: Record<GitFileStatusView, { glyph: string; label: string }> = {
  added: { glyph: "A", label: "added" },
  modified: { glyph: "M", label: "modified" },
  deleted: { glyph: "D", label: "deleted" },
  renamed: { glyph: "R", label: "renamed" },
  copied: { glyph: "C", label: "copied" },
  type_changed: { glyph: "T", label: "type changed" },
  unmerged: { glyph: "U", label: "unmerged" },
  untracked: { glyph: "?", label: "untracked" },
  ignored: { glyph: "•", label: "ignored" },
  unknown: { glyph: "•", label: "unknown" },
};

/** The glyph and human word for one status. */
export function statusGlyph(status: GitFileStatusView): { glyph: string; label: string } {
  return STATUS_GLYPHS[status] ?? { glyph: "•", label: "unknown" };
}

function rowFromStatus(row: GitStatusFileView): ScmFileRow {
  const glyph = statusGlyph(row.status);
  return {
    key: `${row.staged ? "staged" : "worktree"}:${row.path}`,
    path: row.path,
    oldPath: row.old_path ?? null,
    status: row.status,
    staged: row.staged,
    glyph: glyph.glyph,
    label: glyph.label,
  };
}

/** Group a status response into the three lists, with the header counts. */
export function groupStatus(status: GitStatusResponse | null): ChangedGroups {
  if (status === null) {
    return {
      staged: [],
      changes: [],
      untracked: [],
      counts: { staged: 0, changes: 0, untracked: 0 },
    };
  }
  const staged: ScmFileRow[] = [];
  const changes: ScmFileRow[] = [];
  const untracked: ScmFileRow[] = [];
  for (const row of status.files) {
    const view = rowFromStatus(row);
    if (row.staged) {
      staged.push(view);
    } else if (row.status === "untracked") {
      untracked.push(view);
    } else if (row.status !== "ignored") {
      changes.push(view);
    }
  }
  const byPath = (left: ScmFileRow, right: ScmFileRow): number =>
    left.path.localeCompare(right.path);
  staged.sort(byPath);
  changes.sort(byPath);
  untracked.sort(byPath);
  return {
    staged,
    changes,
    untracked,
    counts: { staged: staged.length, changes: changes.length, untracked: untracked.length },
  };
}

/** The header line the changes groups paint (`3 staged · 2 changes · 1 untracked`). */
export function changesSummary(groups: ChangedGroups): string {
  const parts = [
    `${groups.counts.staged} staged`,
    `${groups.counts.changes} ${groups.counts.changes === 1 ? "change" : "changes"}`,
    `${groups.counts.untracked} untracked`,
  ];
  return parts.join(" · ");
}

/** The branch line: `main ↑2 ↓0` (detached HEAD is a named state, never a blank). */
export function branchLabel(
  status: GitStatusResponse | null,
  branches: GitBranchesResponse | null,
): string {
  if (status === null) {
    return "no repository";
  }
  const branch = status.branch ?? branches?.current ?? null;
  if (branch === null) {
    return "detached HEAD";
  }
  const ahead = status.ahead > 0 ? ` ↑${status.ahead}` : "";
  const behind = status.behind > 0 ? ` ↓${status.behind}` : "";
  const upstream = status.upstream !== undefined ? ` → ${status.upstream}` : "";
  return `${branch}${upstream}${ahead}${behind}`;
}

/** One actionable view of a hunk listing row. */
export interface HunkRowView {
  /** Stable key: side + path. */
  key: string;
  /** The owning file. */
  file: GitHunkFileView;
  /** Its hunks, ready to paint. */
  hunks: GitHunkView[];
  /** True when the row can take a stage action. */
  canStage: boolean;
  /** True when the row can take an unstage action. */
  canUnstage: boolean;
  /** True when the row can take a discard action. */
  canDiscard: boolean;
  /** Why no action is offered, when none is. */
  note: string | null;
}

/** The action table: unstaged rows can stage/discard, staged rows can unstage; binary/cut rows
 * have no hunk actions at all (the engine refuses them), and an unmerged row has no hunks. */
export function hunkRowView(file: GitHunkFileView): HunkRowView {
  const key = `${file.staged ? "staged" : "worktree"}:${file.path}`;
  if (file.binary) {
    return {
      key,
      file,
      hunks: [],
      canStage: false,
      canUnstage: false,
      canDiscard: false,
      note: "binary · no hunks to decide; stage or unstage the whole file",
    };
  }
  if (file.truncated) {
    return {
      key,
      file,
      hunks: file.hunks,
      canStage: false,
      canUnstage: false,
      canDiscard: false,
      note: `patch cut at ${Math.round(HUNK_LIMITS.patchBytes / 1024)} KiB · decide with git directly`,
    };
  }
  if (file.status === "unmerged") {
    return {
      key,
      file,
      hunks: file.hunks,
      canStage: false,
      canUnstage: false,
      canDiscard: false,
      note: "merge conflict · resolve it before hunk decisions",
    };
  }
  return {
    key,
    file,
    hunks: file.hunks,
    canStage: !file.staged,
    canUnstage: file.staged,
    canDiscard: !file.staged,
    note: null,
  };
}

/** Flatten a listing into the actionable rows, unstaged side first (as the old details view did). */
export function hunkRows(listing: GitHunksResponse | null): HunkRowView[] {
  if (listing === null) {
    return [];
  }
  const rows = listing.files.map(hunkRowView);
  return rows.sort((left, right) => {
    const byPath = left.file.path.localeCompare(right.file.path);
    if (byPath !== 0) {
      return byPath;
    }
    return Number(left.file.staged) - Number(right.file.staged);
  });
}

/** One hunk decision the keyboard or a button asks for. */
export interface HunkCommand {
  /** The wire decision, when the side allows it. */
  decision: GitHunkDecisionView | null;
  /** The refusal wording when the side does not allow it. */
  refusal: string | null;
}

/** Map a keyboard letter / button to a decision for one row (wrong-side keys explain, never act). */
export function decisionFor(row: HunkRowView, key: "S" | "U" | "D"): HunkCommand {
  switch (key) {
    case "S":
      return row.canStage
        ? { decision: "stage", refusal: null }
        : { decision: null, refusal: "this hunk is already staged" };
    case "U":
      return row.canUnstage
        ? { decision: "unstage", refusal: null }
        : { decision: null, refusal: "this hunk is unstaged; only a staged hunk can be unstaged" };
    case "D":
      return row.canDiscard
        ? { decision: "discard", refusal: null }
        : { decision: null, refusal: "a staged hunk cannot be discarded; unstage it first" };
    default:
      return { decision: null, refusal: "unknown key" };
  }
}

/** The keyboard mapping's display (the hunk list's help line). */
export const HUNK_KEYS = "S stage · U unstage · D discard · ↑↓ move · Enter confirm discard";

/** One hunk-line row with both gutters and the `\ No newline` marker. */
export interface DiffRow {
  /** `context` | `added` | `removed`. */
  kind: GitHunkLineView["kind"];
  /** The old-side line number, when one applies. */
  oldLine: number | null;
  /** The new-side line number, when one applies. */
  newLine: number | null;
  /** The line text (without its terminator). */
  text: string;
  /** True when the following marker is `\ No newline at end of file`. */
  noNewline: boolean;
}

/** Expand one hunk into numbered diff rows (the unified view's two gutters). */
export function hunkDiffRows(hunk: GitHunkView): DiffRow[] {
  const rows: DiffRow[] = [];
  let oldLine = hunk.old_start;
  let newLine = hunk.new_start;
  for (const line of hunk.lines) {
    switch (line.kind) {
      case "context":
        rows.push({
          kind: "context",
          oldLine,
          newLine,
          text: line.text,
          noNewline: line.no_newline,
        });
        oldLine += 1;
        newLine += 1;
        break;
      case "removed":
        rows.push({
          kind: "removed",
          oldLine,
          newLine: null,
          text: line.text,
          noNewline: line.no_newline,
        });
        oldLine += 1;
        break;
      case "added":
        rows.push({
          kind: "added",
          oldLine: null,
          newLine,
          text: line.text,
          noNewline: line.no_newline,
        });
        newLine += 1;
        break;
    }
  }
  return rows;
}

/** Every line of a file diff, in order. */
export function diffRows(diff: GitDiffResponse | null): DiffRow[] {
  if (diff === null) {
    return [];
  }
  return diff.hunks.flatMap(hunkDiffRows);
}

/** The per-file stat line (`+3 −1`). */
export function fileStats(file: GitHunkFileView): string {
  return `+${file.added} −${file.removed}`;
}

/** The unified patch's display cap (the engine's own cap; the client never re-cuts below it). */
export const PATCH_DISPLAY_MAX_BYTES = 512 * 1024;

/** True when a diff is too large to paint and must be shown as a notice instead. */
export function diffIsDisplayable(diff: GitDiffResponse | null): boolean {
  return diff !== null && !diff.binary && diff.patch.length <= PATCH_DISPLAY_MAX_BYTES;
}

/** The truncation notes the panel shows for a listing (never a silent cut). */
export function truncationNotes(listing: GitHunksResponse | null): string[] {
  if (listing === null) {
    return [];
  }
  const notes: string[] = [];
  if (listing.files_truncated) {
    notes.push(
      `showing ${listing.files.length} of ${listing.files_total} files (cap ${HUNK_LIMITS.files})`,
    );
  }
  if (listing.hunks_truncated) {
    notes.push(`hunk list cut at ${HUNK_LIMITS.hunks} hunks`);
  }
  return notes;
}

/** The commit box's gate: empty message and no staged changes are disabled states, not errors. */
export interface CommitGate {
  /** True when Commit can run. */
  enabled: boolean;
  /** Why it cannot, when it cannot. */
  reason: string | null;
}

/** Decide whether the commit button is enabled. */
export function commitGate(
  status: GitStatusResponse | null,
  message: string,
  amend: boolean,
): CommitGate {
  if (status === null) {
    return { enabled: false, reason: "no repository" };
  }
  const trimmed = message.trim();
  if (trimmed.length === 0) {
    return { enabled: false, reason: "a commit message is required" };
  }
  if (message.length > COMMIT_MESSAGE_MAX_CHARS) {
    return {
      enabled: false,
      reason: `the message exceeds ${COMMIT_MESSAGE_MAX_CHARS.toLocaleString()} characters`,
    };
  }
  const stagedRows = status.files.filter((row) => row.staged).length;
  if (!amend && stagedRows === 0) {
    return { enabled: false, reason: "nothing is staged" };
  }
  return { enabled: true, reason: null };
}

/** The first line of the commit message (what the success note shows). */
export function commitSummary(message: string): string {
  return message.trim().split(/\r?\n/, 1)[0] ?? "";
}

/** The branch-name rules the engine enforces (a client-side hint, not the authority). */
export function branchNameError(branch: string): string | null {
  if (branch.length === 0) {
    return "a branch name is required";
  }
  if (branch.length > 200) {
    return "branch names are at most 200 characters";
  }
  if (!/^[A-Za-z0-9]/.test(branch)) {
    return "a branch name starts with a letter or digit";
  }
  if (branch.includes("..")) {
    return "a branch name may not contain '..'";
  }
  if (!/^[A-Za-z0-9._/-]+$/.test(branch)) {
    return "branch names may only use letters, digits, '.', '_', '/' and '-'";
  }
  return null;
}

/** The branch rows' label (`main ↑1 ↓2 · current`). */
export function branchRowLabel(row: GitBranchView): string {
  const ahead = row.ahead > 0 ? ` ↑${row.ahead}` : "";
  const behind = row.behind > 0 ? ` ↓${row.behind}` : "";
  return `${row.name}${ahead}${behind}${row.current ? " · current" : ""}`;
}

/** One log row (`abc1234 · subject · author`). */
export function commitRowLabel(commit: GitCommitView): string {
  return `${commit.short} · ${commit.subject} · ${commit.author}`;
}

/** The attribution label for one row (always states the heuristic and its confidence). */
export function attributionLabel(file: GitHunkFileView): string | null {
  if (file.agent_session === undefined || file.agent_session === null) {
    return null;
  }
  const confidence = confidenceWord(file.agent_session_confidence);
  const source = file.agent_session_source ?? "unknown";
  return `agent ${file.agent_session} · ${confidence} (${source}) · heuristic, not proof`;
}

function confidenceWord(confidence: GitAttributionConfidenceView | null | undefined): string {
  switch (confidence) {
    case "confirmed":
      return "confirmed";
    case "likely":
      return "likely";
    default:
      return "unconfirmed";
  }
}

/** The listing's attribution summary line. */
export function attributionSummary(listing: GitHunksResponse | null): string {
  if (listing === null) {
    return "";
  }
  if (listing.attribution.rows === 0) {
    return "no files are linked to an agent session";
  }
  return `${listing.attribution.rows} ${listing.attribution.rows === 1 ? "file is" : "files are"} linked to an agent session · ${listing.attribution.source}`;
}

/** How a refused decision is handled: refresh-only refusals clear the list; manual refusals do not. */
export interface DecisionFailurePlan {
  /** True when the listing must be refetched before the next decision. */
  refresh: boolean;
  /** Whether the action could be retried after the refresh. */
  retryable: boolean;
  /** The note the panel shows. */
  note: string;
}

/** Classify a decision refusal by the engine's error code. */
export function decisionFailurePlan(code: string, message: string): DecisionFailurePlan {
  switch (code) {
    case "git_stale":
      return {
        refresh: true,
        retryable: true,
        note: `stale listing · refreshed, decide again (${message})`,
      };
    case "git_hunk_conflict":
      return {
        refresh: true,
        retryable: true,
        note: `hunk conflict · the file changed since the list · refreshed, decide again (${message})`,
      };
    case "binary_file":
      return { refresh: false, retryable: false, note: `binary · ${message}` };
    case "git_patch_too_large":
      return { refresh: false, retryable: false, note: `patch too large · ${message}` };
    case "git_invalid_hunk":
    case "git_invalid_decision":
      return { refresh: true, retryable: false, note: `stale decision · refreshed (${message})` };
    case "workspace_not_trusted":
      return { refresh: false, retryable: false, note: `untrusted workspace · ${message}` };
    default:
      return { refresh: false, retryable: false, note: message };
  }
}

/** A mutation result's note (never a fabricated success; `already_staged` says so). */
export function decisionNote(
  decision: GitHunkDecisionView,
  applied: boolean,
  alreadyStaged: boolean,
): string {
  if (alreadyStaged) {
    return "already staged · refresh shows the current sides";
  }
  if (!applied) {
    return `${decision} was a no-op`;
  }
  switch (decision) {
    case "stage":
      return "hunk staged";
    case "unstage":
      return "hunk unstaged";
    case "discard":
      return "hunk discarded from the work tree";
  }
}

/** The discard confirmation's wording (the only destructive verb opens a dialog). */
export const DISCARD_CONFIRMATION = {
  title: "Discard this hunk?",
  body: "The change is removed from the work tree. This cannot be undone from codedon.",
  confirm: "Discard hunk",
  cancel: "Keep it",
} as const;
