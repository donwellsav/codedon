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
import type { GitBlameResponse } from "../api/generated/GitBlameResponse";
import type { GitCommitDetailResponse } from "../api/generated/GitCommitDetailResponse";
import type { GitBranchView } from "../api/generated/GitBranchView";
import type { GitBranchesResponse } from "../api/generated/GitBranchesResponse";
import type { GitCommitView } from "../api/generated/GitCommitView";
import type { GitConflictActionView } from "../api/generated/GitConflictActionView";
import type { GitConflictCodeView } from "../api/generated/GitConflictCodeView";
import type { GitConflictDataResponse } from "../api/generated/GitConflictDataResponse";
import type { GitConflictFileView } from "../api/generated/GitConflictFileView";
import type { GitConflictKindView } from "../api/generated/GitConflictKindView";
import type { GitConflictOperationView } from "../api/generated/GitConflictOperationView";
import type { GitConflictRegionView } from "../api/generated/GitConflictRegionView";
import type { GitConflictsResponse } from "../api/generated/GitConflictsResponse";
import type { GitDiffResponse } from "../api/generated/GitDiffResponse";
import type { GitFileEncodingView } from "../api/generated/GitFileEncodingView";
import type { GitFileInfoResponse } from "../api/generated/GitFileInfoResponse";
import type { GitFileStatusView } from "../api/generated/GitFileStatusView";
import type { GitHunkDecisionView } from "../api/generated/GitHunkDecisionView";
import type { GitHunkFileView } from "../api/generated/GitHunkFileView";
import type { GitHunkLineView } from "../api/generated/GitHunkLineView";
import type { GitHunkView } from "../api/generated/GitHunkView";
import type { GitHistoryCommitView } from "../api/generated/GitHistoryCommitView";
import type { GitHistoryResponse } from "../api/generated/GitHistoryResponse";
import type { GitHunksResponse } from "../api/generated/GitHunksResponse";
import type { GitLineSelectionView } from "../api/generated/GitLineSelectionView";
import type { GitOperationResponse } from "../api/generated/GitOperationResponse";
import type { GitOutlineResponse } from "../api/generated/GitOutlineResponse";
import type { GitRemoteResponse } from "../api/generated/GitRemoteResponse";
import type { GitRemotesResponse } from "../api/generated/GitRemotesResponse";
import type { GitRevertResponse } from "../api/generated/GitRevertResponse";
import type { GitSideInfoView } from "../api/generated/GitSideInfoView";
import type { GitStartOperationView } from "../api/generated/GitStartOperationView";
import type { GitStatusFileView } from "../api/generated/GitStatusFileView";
import type { GitStatusResponse } from "../api/generated/GitStatusResponse";
import type { GitSubmoduleActionView } from "../api/generated/GitSubmoduleActionView";
import type { GitSubmoduleStateView } from "../api/generated/GitSubmoduleStateView";
import type { GitSubmoduleView } from "../api/generated/GitSubmoduleView";
import type { GitSubmodulesResponse } from "../api/generated/GitSubmodulesResponse";
import type { GitTagView } from "../api/generated/GitTagView";
import type { GitTagsResponse } from "../api/generated/GitTagsResponse";
import type { GitWorktreeView } from "../api/generated/GitWorktreeView";
import type { GitWorktreesResponse } from "../api/generated/GitWorktreesResponse";
import type { JobView } from "../api/generated/JobView";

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
export const HUNK_KEYS =
  "S stage hunk · U unstage hunk · D discard hunk · Space select line · Shift+click range · ↑↓ move";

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

// ── per-line selection (gap phase, schema revision 27) ─────────────────────────────────────

/** The per-request line caps the engine enforces (echoed so the panel can disable first). */
export const LINE_LIMITS = { hunks: 200, lines: 4_096 } as const;

/**
 * One selected line, keyed by `rowKey \0 hunkId \0 index`.
 *
 * A key is opaque to React; [`wireSelection`] parses it back into the contract's hunk-id/index
 * form. The selection is content-addressed through the hunk id, so a refresh that changes the
 * patch clears the stale selection instead of applying the wrong lines.
 */
export function lineSelectionKey(rowKey: string, hunkId: string, lineIndex: number): string {
  return `${rowKey}\u0000${hunkId}\u0000${lineIndex}`;
}

interface ParsedLineKey {
  rowKey: string;
  hunkId: string;
  index: number;
}

function parseLineKey(key: string): ParsedLineKey | null {
  const parts = key.split("\u0000");
  if (parts.length !== 3) {
    return null;
  }
  const [rowKey, hunkId, raw] = parts;
  if (rowKey === undefined || hunkId === undefined || raw === undefined) {
    return null;
  }
  const index = Number.parseInt(raw, 10);
  if (!Number.isInteger(index) || index < 0) {
    return null;
  }
  return { rowKey, hunkId, index };
}

/** True when a hunk line can be selected (context lines are unchanged, so never are). */
export function lineIsSelectable(line: GitHunkLineView): boolean {
  return line.kind !== "context";
}

/** Toggle one line in the selection (a new set; the input is never mutated). */
export function toggleLineSelection(selection: ReadonlySet<string>, key: string): Set<string> {
  const next = new Set(selection);
  if (next.has(key)) {
    next.delete(key);
  } else {
    next.add(key);
  }
  return next;
}

/** Select every changed line between two indices of one hunk (a shift-click range). */
export function selectLineRange(
  selection: ReadonlySet<string>,
  rowKey: string,
  hunk: GitHunkView,
  from: number,
  to: number,
): Set<string> {
  const next = new Set(selection);
  const low = Math.min(from, to);
  const high = Math.max(from, to);
  for (let index = low; index <= high; index += 1) {
    const line = hunk.lines[index];
    if (line !== undefined && lineIsSelectable(line)) {
      next.add(lineSelectionKey(rowKey, hunk.id, index));
    }
  }
  return next;
}

/** Select (or clear) every changed line of one hunk. */
export function selectWholeHunk(
  selection: ReadonlySet<string>,
  rowKey: string,
  hunk: GitHunkView,
  selected: boolean,
): Set<string> {
  const next = new Set(selection);
  hunk.lines.forEach((line, index) => {
    if (!lineIsSelectable(line)) {
      return;
    }
    const key = lineSelectionKey(rowKey, hunk.id, index);
    if (selected) {
      next.add(key);
    } else {
      next.delete(key);
    }
  });
  return next;
}

/** The number of selected lines. */
export function selectedLineCount(selection: ReadonlySet<string>): number {
  return selection.size;
}

/** One row's wire selection plus the guard the request needs. */
export interface WireLineSelection {
  rowKey: string;
  path: string;
  staged: boolean;
  baseSha256: string;
  selection: GitLineSelectionView[];
}

/** The rows sharing one side + path the selection targets, or a refusal when it spans them. */
export function resolveLineSelection(
  rows: readonly HunkRowView[],
  selection: ReadonlySet<string>,
): {
  wire: WireLineSelection | null;
  refusal: string | null;
  canStage: boolean;
  canUnstage: boolean;
} {
  if (selection.size === 0) {
    return {
      wire: null,
      refusal: "select at least one changed line",
      canStage: false,
      canUnstage: false,
    };
  }
  const byRow = new Map<string, Map<string, number[]>>();
  let rowKey: string | null = null;
  for (const key of selection) {
    const parsed = parseLineKey(key);
    if (parsed === null) {
      continue;
    }
    if (rowKey === null) {
      rowKey = parsed.rowKey;
    } else if (rowKey !== parsed.rowKey) {
      return {
        wire: null,
        refusal: "select lines from one file and side at a time",
        canStage: false,
        canUnstage: false,
      };
    }
    const hunks = byRow.get(parsed.rowKey) ?? new Map<string, number[]>();
    const lines = hunks.get(parsed.hunkId) ?? [];
    lines.push(parsed.index);
    hunks.set(parsed.hunkId, lines);
    byRow.set(parsed.rowKey, hunks);
  }
  if (rowKey === null) {
    return {
      wire: null,
      refusal: "select at least one changed line",
      canStage: false,
      canUnstage: false,
    };
  }
  const row = rows.find((candidate) => candidate.key === rowKey);
  if (row === undefined) {
    return {
      wire: null,
      refusal: "the file changed since these lines were listed; refresh and select again",
      canStage: false,
      canUnstage: false,
    };
  }
  if (row.file.binary || row.file.truncated) {
    return {
      wire: null,
      refusal: row.note ?? "this file cannot be decided line by line",
      canStage: false,
      canUnstage: false,
    };
  }
  const hunks = byRow.get(rowKey);
  if (hunks === undefined) {
    return {
      wire: null,
      refusal: "select at least one changed line",
      canStage: false,
      canUnstage: false,
    };
  }
  let total = 0;
  for (const lines of hunks.values()) {
    total += lines.length;
  }
  if (total > LINE_LIMITS.lines || hunks.size > LINE_LIMITS.hunks) {
    return {
      wire: null,
      refusal: `at most ${LINE_LIMITS.lines} lines in ${LINE_LIMITS.hunks} hunks can be decided at once`,
      canStage: false,
      canUnstage: false,
    };
  }
  const selectionRows: GitLineSelectionView[] = [...hunks.entries()]
    .map(([hunkId, lines]) => ({
      hunk_id: hunkId,
      lines: [...new Set(lines)].sort((left, right) => left - right),
    }))
    .sort((left, right) => left.hunk_id.localeCompare(right.hunk_id));
  return {
    wire: {
      rowKey,
      path: row.file.path,
      staged: row.file.staged,
      baseSha256: row.file.base_sha256,
      selection: selectionRows,
    },
    refusal: null,
    canStage: row.canStage,
    canUnstage: row.canUnstage,
  };
}

/** The decision words a selected-line aggregate can take, and why not when it cannot. */
export function lineDecisionFor(
  rows: readonly HunkRowView[],
  selection: ReadonlySet<string>,
  action: "stage" | "unstage" | "discard",
): {
  decision: GitHunkDecisionView | null;
  wire: WireLineSelection | null;
  refusal: string | null;
} {
  const resolved = resolveLineSelection(rows, selection);
  if (resolved.wire === null) {
    return { decision: null, wire: null, refusal: resolved.refusal };
  }
  switch (action) {
    case "stage":
      return resolved.canStage
        ? { decision: "stage", wire: resolved.wire, refusal: null }
        : {
            decision: null,
            wire: null,
            refusal: "these lines are already staged; unstage them instead",
          };
    case "unstage":
      return resolved.canUnstage
        ? { decision: "unstage", wire: resolved.wire, refusal: null }
        : {
            decision: null,
            wire: null,
            refusal: "these lines are unstaged; only staged lines can be unstaged",
          };
    case "discard":
      return resolved.canStage
        ? { decision: "discard", wire: resolved.wire, refusal: null }
        : {
            decision: null,
            wire: null,
            refusal: "staged lines cannot be discarded; unstage them first",
          };
  }
}

/** The lines-selection note after a successful decision. */
export function lineDecisionNote(decision: GitHunkDecisionView, lines: number): string {
  const word = lines === 1 ? "line" : "lines";
  switch (decision) {
    case "stage":
      return `staged ${lines} ${word}`;
    case "unstage":
      return `unstaged ${lines} ${word}`;
    case "discard":
      return `discarded ${lines} ${word} from the work tree`;
  }
}

/** The confirmation wording for discarding selected lines (the destructive verb). */
export function discardLinesConfirmation(lines: number): {
  title: string;
  body: string;
  confirm: string;
  cancel: string;
} {
  const word = lines === 1 ? "line" : "lines";
  return {
    title: `Discard ${lines} selected ${word}?`,
    body: `The change is removed from the work tree. This cannot be undone from codedon.`,
    confirm: `Discard ${lines} ${word}`,
    cancel: "Keep them",
  };
}

/** The selection's aria label for one line's checkbox. */
export function lineSelectionLabel(hunk: GitHunkView, index: number): string {
  const line = hunk.lines[index];
  if (line === undefined) {
    return `Select line ${index + 1}`;
  }
  const kind = line.kind === "added" ? "added" : line.kind === "removed" ? "removed" : "context";
  return `Select ${kind} line ${index + 1}: ${line.text.replace(/\r$/, "")}`;
}

/** The hunk list's help line with the line-selection keys. */

// ── the SCM inspector's Info/Outline tabs (gap phase) ──────────────────────────────────────

/** The inspector's two tabs (`Info` / `Outline`), as the old capture framed them. */
export const SCM_INSPECTOR_TABS = [
  { id: "info", label: "Info" },
  { id: "outline", label: "Outline" },
] as const;

/** One Info tab row (`label` / `value`); values are honest words, never blank for an unknown. */
export interface InfoRow {
  label: string;
  value: string;
}

/** A byte count as the Info tab shows it (`512 B`, `1.2 KiB`). */
export function formatFileSize(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

/** The encoding's display word (`UTF-8`, `binary`, …). */
export function encodingLabel(encoding: GitFileEncodingView): string {
  switch (encoding) {
    case "utf8":
      return "UTF-8";
    case "utf16le":
      return "UTF-16 LE";
    case "utf16be":
      return "UTF-16 BE";
    case "binary":
      return "binary";
    case "unknown":
      return "unknown (not UTF-8)";
    case "absent":
      return "absent (deleted in the work tree)";
  }
}

function sideInfoLabel(side: GitSideInfoView): string {
  if (!side.changed) {
    return "unchanged";
  }
  return `+${side.added} −${side.removed}`;
}

/** The Info tab's rows for one changed file (path/status/language/size/stats/encoding/sides). */
export function infoRows(info: GitFileInfoResponse): InfoRow[] {
  const status = statusGlyph(info.status);
  return [
    { label: "Path", value: info.path },
    { label: "Status", value: status.label },
    { label: "Language", value: info.language ?? "unknown" },
    { label: "Size", value: formatFileSize(info.size) },
    {
      label: "Lines",
      value: `+${info.unstaged.added + info.staged.added} −${info.unstaged.removed + info.staged.removed}`,
    },
    { label: "Encoding", value: encodingLabel(info.encoding) },
    { label: "Binary", value: info.binary ? "yes" : "no" },
    { label: "Staged", value: sideInfoLabel(info.staged) },
    { label: "Unstaged", value: sideInfoLabel(info.unstaged) },
  ];
}

/** One Outline tab row, whether it came from the language server or the tree-sitter fallback. */
export interface InspectorOutlineRow {
  name: string;
  kind: string;
  line: number;
  level: number;
  container: string | null;
}

/** Project the tree-sitter route's symbols to the inspector's rows. */
export function outlineRowsFromGit(response: GitOutlineResponse): InspectorOutlineRow[] {
  return response.symbols.map((symbol) => ({
    name: symbol.name,
    kind: symbol.kind,
    line: symbol.line,
    level: symbol.level,
    container: symbol.container ?? null,
  }));
}

/** The Outline tab's source line (`language server` / `tree-sitter fallback`). */
export function outlineSourceLabel(source: "lsp" | "tree_sitter"): string {
  return source === "lsp" ? "language server" : "tree-sitter fallback";
}

/** The Outline tab's aria label for one symbol button. */
export function outlineRowLabel(row: InspectorOutlineRow): string {
  const container = row.container === null ? "" : ` in ${row.container}`;
  return `${row.name} · ${row.kind}${container} · line ${row.line}`;
}

// ── the SCM surfaces: History, Blame and Remote (gap phase git-history, schema revision 29) ──

/** The panel's five surfaces (React Aria tabs). */
export const SCM_SURFACES = [
  { id: "changes", label: "Changes" },
  { id: "history", label: "History" },
  { id: "blame", label: "Blame" },
  { id: "remote", label: "Remote" },
  { id: "worktrees", label: "Worktrees" },
  { id: "merge", label: "Merge" },
  { id: "verify", label: "Verify" },
] as const;

/** The history page size (the engine caps it at 500). */
export const HISTORY_LIMIT_DEFAULT = 50;
/** The engine's history page cap. */
export const HISTORY_LIMIT_MAX = 500;
/** The blame row cap (the engine bounds it at 5,000). */
export const BLAME_LIMIT_MAX = 5_000;

/** One history row as the graph paints it: the commit plus its in-page parent rows. */
export interface HistoryRow {
  commit: GitHistoryCommitView;
  /** Row indices of the parents that are on this page. */
  parentRows: number[];
  /** True when a parent is outside the page (a stub edge is drawn). */
  hasOffPageParent: boolean;
}

/** Project a history page into graph rows (newest first; lanes are the engine's). */
export function historyRows(history: GitHistoryResponse): HistoryRow[] {
  return history.commits.map((commit, row) => {
    const parentRows: number[] = [];
    let hasOffPageParent = false;
    for (const edge of history.edges) {
      if (edge.from !== row) {
        continue;
      }
      if (edge.to === undefined) {
        hasOffPageParent = true;
      } else {
        parentRows.push(edge.to);
      }
    }
    return { commit, parentRows, hasOffPageParent };
  });
}

/** The number of graph columns to paint (at least one). */
export function historyLaneCount(history: GitHistoryResponse): number {
  return Math.max(1, history.lanes);
}

/** A stable colour token for a lane (the palette has eight, then it cycles). */
export function laneColor(lane: number): string {
  return `var(--cd-scm-lane-${(lane % 8) + 1})`;
}

/** Strip git's `HEAD -> ` decoration prefix for a chip label. */
export function refLabel(ref: string): string {
  return ref.replace(/^HEAD -> /, "");
}

/** One history row's aria label: short hash, subject, refs and relative author time. */
export function historyRowLabel(commit: GitHistoryCommitView, nowMs?: number): string {
  const refs = commit.refs.length === 0 ? "" : ` · ${commit.refs.map(refLabel).join(", ")}`;
  return `${commit.short} · ${commit.subject} · ${commit.author}, ${relativeAge(commit.author_time, nowMs)}${refs}`;
}

/** A human relative age for an RFC 3339 timestamp (deterministic when `nowMs` is supplied). */
export function relativeAge(timestamp: string, nowMs?: number): string {
  const parsed = Date.parse(timestamp);
  if (Number.isNaN(parsed)) {
    return "unknown";
  }
  const now = nowMs ?? Date.now();
  const seconds = Math.max(0, Math.floor((now - parsed) / 1_000));
  if (seconds < 60) {
    return "just now";
  }
  if (seconds < 3_600) {
    return `${Math.floor(seconds / 60)}m ago`;
  }
  if (seconds < 86_400) {
    return `${Math.floor(seconds / 3_600)}h ago`;
  }
  if (seconds < 31_536_000) {
    return `${Math.floor(seconds / 86_400)}d ago`;
  }
  return `${Math.floor(seconds / 31_536_000)}y ago`;
}

/** The history panel's header summary. */
export function historySummary(history: GitHistoryResponse | null): string {
  if (history === null) {
    return "Loading history…";
  }
  if (history.commits.length === 0) {
    return "No commits yet.";
  }
  const branch = history.branch === undefined ? "detached HEAD" : history.branch;
  const path = history.path === undefined ? "" : ` for ${history.path}`;
  return `${history.commits.length} commit${history.commits.length === 1 ? "" : "s"}${path} on ${branch}${history.truncated ? " (more available)" : ""}`;
}

/** The next page size after one "load more" press. */
export function nextHistoryLimit(current: number): number {
  return Math.min(HISTORY_LIMIT_MAX, Math.max(HISTORY_LIMIT_DEFAULT, current * 2));
}

/** The commit detail's headline. */
export function commitDetailTitle(detail: GitCommitDetailResponse): string {
  return `${detail.short} · ${detail.subject}`;
}

/** One changed-file row's label in the commit detail (`status path (+a −r)`). */
export function commitFileLabel(file: GitCommitDetailResponse["files"][number]): string {
  const stats =
    file.added === undefined || file.removed === undefined
      ? "binary"
      : `+${file.added} −${file.removed}`;
  const rename = file.old_path === undefined ? "" : ` (from ${file.old_path})`;
  return `${file.status} ${file.path}${rename} · ${stats}`;
}

/** The commit detail's body text, or an explicit "none". */
export function commitBodyText(detail: GitCommitDetailResponse): string {
  return detail.body.trim().length === 0 ? "(no message body)" : detail.body.trim();
}

/** One blame row as the strip paints it. */
export interface BlameRow {
  line: number;
  commit: string;
  short: string;
  author: string;
  age: string;
  summary: string;
  boundary: boolean;
  /** The tree-relative fraction of the file history this row represents (0..1). */
  weight: number;
}

function blameWeight(order: number, total: number): number {
  if (total <= 1) {
    return 1;
  }
  return 1 - order / total;
}

/** Project a blame response into strip rows (the commit order is the strip's weight ramp). */
export function blameRows(response: GitBlameResponse, nowMs?: number): BlameRow[] {
  const distinct: string[] = [];
  for (const line of response.lines) {
    if (!distinct.includes(line.commit)) {
      distinct.push(line.commit);
    }
  }
  return response.lines.map((line) => ({
    line: line.line,
    commit: line.commit,
    short: line.short,
    author: line.author,
    age: relativeAge(line.author_time, nowMs),
    summary: line.summary,
    boundary: line.boundary,
    weight: blameWeight(distinct.indexOf(line.commit), distinct.length),
  }));
}

/** The blame panel's header summary, honest about truncation and binary content. */
export function blameSummary(response: GitBlameResponse | null): string {
  if (response === null) {
    return "Loading blame…";
  }
  if (response.binary) {
    return "This file is binary; there are no text lines to blame.";
  }
  if (response.lines.length === 0) {
    return "This file has no lines to blame.";
  }
  const authors = new Set(response.lines.map((line) => line.author)).size;
  return `${response.total_lines} line${response.total_lines === 1 ? "" : "s"} · ${authors} author${authors === 1 ? "" : "s"}${response.truncated ? " (first 5,000 rows)" : ""}`;
}

/** One blame row's aria label (also its tooltip text). */
export function blameRowLabel(row: BlameRow): string {
  return `line ${row.line}: ${row.short} ${row.author}, ${row.age} — ${row.summary}${row.boundary ? " (boundary commit)" : ""}`;
}

/** The first path of the checked-out document tab, or null (the editor's open file). */
export function activeFilePath(tabId: string | null): string | null {
  if (tabId === null) {
    return null;
  }
  const separator = tabId.indexOf(":");
  if (separator < 0 || separator === tabId.length - 1) {
    return null;
  }
  return tabId.slice(separator + 1);
}

/** The operation a remote panel button runs. */
export type RemoteVerb = "fetch" | "pull" | "push";

/** Whether a remote verb may run, and the reason it may not. */
export function remoteGate(
  remotes: GitRemotesResponse | null,
  operation: RemoteVerb,
): { enabled: boolean; reason: string } {
  if (remotes === null) {
    return { enabled: false, reason: "Loading remotes…" };
  }
  if (remotes.remotes.length === 0) {
    return {
      enabled: false,
      reason: "This repository has no remote; add one in a terminal first.",
    };
  }
  if (operation === "fetch") {
    return { enabled: true, reason: "Download the remote's refs; the work tree is untouched." };
  }
  if (remotes.current === undefined) {
    return { enabled: false, reason: "HEAD is detached; check out a branch first." };
  }
  const withUpstream = remotes.remotes.find((remote) => remote.upstream !== undefined);
  if (withUpstream === undefined) {
    return {
      enabled: false,
      reason: "The branch has no upstream; set one with `git branch --set-upstream-to` first.",
    };
  }
  if (operation === "pull") {
    return {
      enabled: true,
      reason: `Fast-forward ${remotes.current} from ${withUpstream.upstream}; never merges or rebases.`,
    };
  }
  if (withUpstream.behind > 0) {
    return {
      enabled: false,
      reason: `The branch is ${withUpstream.behind} behind its upstream; pull first (push is never forced).`,
    };
  }
  return {
    enabled: true,
    reason: `Push ${remotes.current} to ${withUpstream.upstream}; never forced.`,
  };
}

/** One remote row's label (`origin · url · upstream ↑ahead ↓behind`). */
export function remoteRowLabel(remote: GitRemotesResponse["remotes"][number]): string {
  const upstream = remote.upstream === undefined ? "no upstream" : remote.upstream;
  return `${remote.name} · ${remote.url} · ${upstream} ↑${remote.ahead} ↓${remote.behind}`;
}

/** The remotes panel's header summary. */
export function remotesSummary(remotes: GitRemotesResponse | null): string {
  if (remotes === null) {
    return "Loading remotes…";
  }
  if (remotes.remotes.length === 0) {
    return "No remotes configured.";
  }
  const current = remotes.current === undefined ? "detached HEAD" : remotes.current;
  return `${remotes.remotes.length} remote${remotes.remotes.length === 1 ? "" : "s"} · ${current}`;
}

/** One network verb's outcome as one line (the result panel's headline). */
export function remoteResultNote(response: GitRemoteResponse): string {
  const branch = response.branch === undefined ? "" : ` ${response.branch}`;
  if (response.up_to_date) {
    return `${response.operation}: ${response.remote}${branch} — already up to date (${response.duration_ms} ms).`;
  }
  if (response.updated) {
    return `${response.operation}: ${response.remote}${branch} — updated (${response.duration_ms} ms).`;
  }
  return `${response.operation}: ${response.remote}${branch} — finished (${response.duration_ms} ms).`;
}

/** The progress lines the remote panel's log region shows. */
export function remoteStepLines(response: GitRemoteResponse | null): string[] {
  if (response === null) {
    return [];
  }
  const lines = response.steps.map((step) => `${step.stage}: ${step.line}`);
  if (response.steps_truncated) {
    lines.push("… more output was produced than the 200-line cap keeps.");
  }
  return lines;
}

/** A typed refusal plan for the network verbs (`code` is the engine's error code). */
export interface RemoteFailurePlan {
  code: string;
  title: string;
  body: string;
}

const REMOTE_FAILURE_PLANS: Record<string, { title: string; body: string }> = {
  git_no_remote: {
    title: "No remote",
    body: "This repository has no configured remote. Add one in a terminal, then refresh.",
  },
  git_no_upstream: {
    title: "No upstream",
    body: "The checked-out branch has no upstream. Set one with `git branch --set-upstream-to` first.",
  },
  git_detached_head: {
    title: "Detached HEAD",
    body: "Pull and push need a branch. Check one out first; a fetch still works.",
  },
  git_auth_failed: {
    title: "Authentication failed",
    body: "The remote refused the credentials and this engine never prompts. Configure a credential helper or an SSH agent in a terminal, then retry.",
  },
  git_diverged: {
    title: "Diverged",
    body: "The local and remote histories diverged. Nothing was merged, rebased or forced; reconcile explicitly.",
  },
  git_non_fast_forward: {
    title: "Not a fast-forward",
    body: "The push was rejected because it would not fast-forward. Pull and reconcile; this engine never force-pushes.",
  },
  git_remote_rejected: {
    title: "Rejected by the remote",
    body: "The remote refused the operation (a protected branch, a hook or a stale ref). Nothing was forced.",
  },
  git_timeout: {
    title: "Timed out",
    body: "The network operation exceeded its 120 s clock and was killed.",
  },
};

/** Map a typed refusal code to an explained failure plan (unknown codes keep the message). */
export function remoteFailurePlan(code: string, message: string): RemoteFailurePlan {
  const plan = REMOTE_FAILURE_PLANS[code];
  if (plan === undefined) {
    return { code, title: "Remote operation failed", body: message };
  }
  return { code, title: plan.title, body: plan.body };
}

// ── remote jobs & branch management (gap phase, schema revision 31) ───────────────────────

/** One branch row the branch menu paints (local rows first, then remote-tracking rows). */
export interface BranchRow {
  /** Stable key (`local:<name>` / `remote:<name>`). */
  key: string;
  /** The branch name (the short ref for a remote-tracking row). */
  name: string;
  /** Which side the row came from. */
  kind: "local" | "remote";
  /** True for the checked-out branch. */
  current: boolean;
  /** The configured upstream, when one is set. */
  upstream: string | null;
  /** The drift against the upstream (local counterpart's drift for a remote row). */
  ahead: number;
  behind: number;
  /** The row's accessible label. */
  label: string;
}

/** Flatten the engine's branch listing into the menu's rows. */
export function branchRows(branches: GitBranchesResponse | null): BranchRow[] {
  if (branches === null) {
    return [];
  }
  const rows: BranchRow[] = branches.locals.map((branch) => ({
    key: `local:${branch.name}`,
    name: branch.name,
    kind: "local" as const,
    current: branch.current,
    upstream: branch.upstream ?? null,
    ahead: branch.ahead,
    behind: branch.behind,
    label: branchRowLabelOf(branch),
  }));
  for (const remote of branches.remotes) {
    rows.push({
      key: `remote:${remote.name}`,
      name: remote.name,
      kind: "remote",
      current: false,
      upstream: null,
      ahead: remote.ahead,
      behind: remote.behind,
      label: `${remote.name} (remote-tracking) ↑${remote.ahead} ↓${remote.behind}`,
    });
  }
  return rows;
}

function branchRowLabelOf(branch: GitBranchView): string {
  const markers = [
    branch.current ? "current" : "",
    branch.upstream === undefined ? "no upstream" : branch.upstream,
    `↑${branch.ahead}`,
    `↓${branch.behind}`,
  ]
    .filter((part) => part.length > 0)
    .join(" · ");
  return `${branch.name} · ${markers}`;
}

/** The branch menu's header summary. */
export function branchesSummary(branches: GitBranchesResponse | null): string {
  if (branches === null) {
    return "Loading branches…";
  }
  const locals = branches.locals.length;
  const remotes = branches.remotes.length;
  const current = branches.current === undefined ? "detached HEAD" : branches.current;
  return `${locals} local · ${remotes} remote-tracking · ${current}`;
}

/** Why a delete of `row` is refused before the request is sent (null when it may be sent). */
export function branchDeleteRefusal(row: BranchRow): string | null {
  if (row.kind === "remote") {
    return null;
  }
  if (row.current) {
    return "The checked-out branch is protected; switch to another branch first.";
  }
  return null;
}

/** Why an upstream change is refused before the request is sent (null when it may be sent). */
export function branchUpstreamRefusal(row: BranchRow): string | null {
  if (row.kind === "remote") {
    return "A remote-tracking branch cannot have an upstream of its own.";
  }
  return null;
}

/** The branch action a menu item starts. */
export type BranchAction = "create" | "rename" | "delete" | "upstream" | "unset-upstream";

/** One branch action's dialog title. */
export function branchDialogTitle(action: BranchAction): string {
  switch (action) {
    case "create":
      return "Create branch";
    case "rename":
      return "Rename branch";
    case "delete":
      return "Delete branch";
    case "upstream":
      return "Set upstream";
    case "unset-upstream":
      return "Unset upstream";
  }
}

/** The note a settled branch action leaves in the panel. */
export function branchActionResultNote(
  action: BranchAction,
  branch: string,
  detail: string | null,
): string {
  switch (action) {
    case "create":
      return `Created branch ${branch}.`;
    case "rename":
      return `Renamed branch to ${branch}.`;
    case "delete":
      return `Deleted ${branch}.`;
    case "upstream":
      return detail === null
        ? `Set ${branch}'s upstream.`
        : `Set ${branch}'s upstream to ${detail}.`;
    case "unset-upstream":
      return `Unset ${branch}'s upstream.`;
  }
}

/** The durable remote job's phase, as one line (never claims work that did not happen). */
export function remoteJobPhaseNote(job: JobView | null): string {
  if (job === null) {
    return "";
  }
  if (job.cancel_requested && (job.phase === "queued" || job.phase === "running")) {
    return `Job ${job.id} — cancelling…`;
  }
  if (job.phase === "interrupted") {
    return `Job ${job.id} — interrupted. The engine stopped before it finished; whether the remote changed is unknown.`;
  }
  if (job.phase === "cancelled") {
    return `Job ${job.id} — cancelled. Whether the remote was partly updated is unknown.`;
  }
  if (job.phase === "failed") {
    return `Job ${job.id} — failed${job.exit_code === undefined ? "" : ` (exit ${job.exit_code})`}.`;
  }
  if (job.phase === "succeeded") {
    return `Job ${job.id} — succeeded.`;
  }
  return `Job ${job.id} — ${job.phase}.`;
}

/** Whether a settled remote job may be retried (the job service's rules, surfaced as a reason). */
export function remoteJobRetryGate(job: JobView | null): {
  enabled: boolean;
  reason: string;
} {
  if (job === null) {
    return { enabled: false, reason: "No job has run yet." };
  }
  if (job.phase === "queued" || job.phase === "running") {
    return { enabled: false, reason: "The job has not settled yet." };
  }
  if (job.phase === "interrupted") {
    return {
      enabled: false,
      reason: "An interrupted job's work is unknown, so it is never retried.",
    };
  }
  if (!job.retryable) {
    return { enabled: false, reason: job.retry_refusal ?? "This job cannot be retried." };
  }
  return { enabled: true, reason: "Re-run the same argv as a new durable job." };
}

/** Whether the durable job may be cancelled right now. */
export function remoteJobCancelGate(job: JobView | null): {
  enabled: boolean;
  reason: string;
} {
  if (job === null) {
    return { enabled: false, reason: "No job has run yet." };
  }
  if (job.phase !== "queued" && job.phase !== "running") {
    return { enabled: false, reason: "The job already settled." };
  }
  if (job.cancel_requested) {
    return { enabled: false, reason: "Cancellation was requested; the job is settling." };
  }
  return { enabled: true, reason: "Kill the git process tree and settle as cancelled." };
}

/** The result headline for a settled remote job (`result` is the typed job result). */
export function remoteJobResultNote(
  result: {
    settled: boolean;
    outcome?: GitRemoteResponse;
    refusal?: { code: string; message: string };
  } | null,
): string {
  if (result === null || !result.settled) {
    return "The job is still running; its progress is the log below.";
  }
  if (result.outcome !== undefined) {
    return remoteResultNote(result.outcome);
  }
  if (result.refusal !== undefined) {
    return `${result.refusal.code}: ${result.refusal.message}`;
  }
  return "The job settled without claiming an outcome (cancelled or interrupted).";
}

// ── history operations (schema revision 43): start merge/rebase/cherry-pick and revert ──────

/** The start verbs the Remote surface offers (a revert has its own History action). */
export const START_OPERATION_KINDS = ["merge", "rebase", "cherry_pick"] as const;

/** The operation's human noun (`merge`, `rebase`, `cherry-pick`). */
export function startOperationLabel(kind: GitStartOperationView): string {
  switch (kind) {
    case "merge":
      return "merge";
    case "rebase":
      return "rebase";
    case "cherry_pick":
      return "cherry-pick";
  }
}

/** The dialog title for starting `kind` (the target is still to be chosen). */
export function startOperationTitle(kind: GitStartOperationView): string {
  switch (kind) {
    case "merge":
      return "Merge a revision into the checked-out branch";
    case "rebase":
      return "Rebase the checked-out branch onto a revision";
    case "cherry_pick":
      return "Cherry-pick a commit onto the checked-out branch";
  }
}

/** The button label that opens `kind`'s dialog. */
export function startOperationButtonLabel(kind: GitStartOperationView): string {
  switch (kind) {
    case "merge":
      return "Merge…";
    case "rebase":
      return "Rebase…";
    case "cherry_pick":
      return "Cherry-pick…";
  }
}

/** The submit label inside `kind`'s dialog. */
export function startOperationActionLabel(kind: GitStartOperationView): string {
  return `Start ${startOperationLabel(kind)}`;
}

/**
 * Why a target revision would be refused before the request is sent (null when it may be sent).
 *
 * The engine validates revisions itself (and is the authority); this is the same shape as a hint so
 * the dialog's disabled state and the engine's `git_invalid_revision` agree in practice.
 */
export function startOperationRefusal(target: string): string | null {
  const trimmed = target.trim();
  if (trimmed.length === 0) {
    return "Enter a branch, tag or commit to integrate.";
  }
  if (trimmed.length > 200) {
    return "A revision selector is at most 200 characters.";
  }
  if (trimmed.includes("..")) {
    return "A revision may not contain '..' (a range is not a revision here).";
  }
  if (!/^[A-Za-z0-9][A-Za-z0-9._/~^@{}]*$/.test(trimmed)) {
    return "A revision starts with a letter or digit and may only use [A-Za-z0-9._/~^@{}] (no whitespace, ':' or '..').";
  }
  return null;
}

/** Why no start verb may run now (null when the Remote surface may offer them). */
export function startOperationsRefusal(conflicts: GitConflictsResponse | null): string | null {
  if (conflicts === null) {
    return "Reading the in-progress operation…";
  }
  if (conflicts.operation !== undefined) {
    return `A ${conflictOperationLabel(conflicts.operation)} is in progress; finish or abort it in the Merge surface first.`;
  }
  return null;
}

/** Whether an operation may start now, and the reason it may not. */
export function startOperationGate(
  conflicts: GitConflictsResponse | null,
  kind: GitStartOperationView,
  target: string,
): { enabled: boolean; reason: string } {
  const blocked = startOperationsRefusal(conflicts);
  if (blocked !== null) {
    return { enabled: false, reason: blocked };
  }
  const refusal = startOperationRefusal(target);
  if (refusal !== null) {
    return { enabled: false, reason: refusal };
  }
  return {
    enabled: true,
    reason: `Runs git ${startOperationLabel(kind)} against ${target.trim()}; never forced and never autostashing.`,
  };
}

function capitalized(value: string): string {
  return value.length === 0 ? value : `${value.slice(0, 1).toUpperCase()}${value.slice(1)}`;
}

/** The note a settled start leaves in the Remote panel (a conflict is never claimed as success). */
export function startOperationResultNote(response: GitOperationResponse): string {
  const label = capitalized(startOperationLabel(response.kind));
  if (response.state === "completed") {
    const head = response.head === undefined ? "" : ` at ${response.head.slice(0, 7)}`;
    return `${label} completed${head}: ${response.summary}`;
  }
  if (response.conflicts === 0) {
    return `${label} stopped with the ${startOperationLabel(response.kind)} still in progress (no conflicted files): ${response.summary}`;
  }
  const files = response.conflicts === 1 ? "file" : "files";
  return `${label} stopped on ${response.conflicts} conflicted ${files}. Resolve them in the Merge surface, then continue or abort. ${response.summary}`;
}

/** True when a start left a conflict the Merge surface must resolve. */
export function startOperationConflicted(response: GitOperationResponse | null): boolean {
  return response !== null && response.state === "conflicted";
}

/** Whether a commit may be reverted now, and the reason it may not. */
export function revertGate(
  conflicts: GitConflictsResponse | null,
  selected: string | null,
): { enabled: boolean; reason: string } {
  if (selected === null) {
    return { enabled: false, reason: "Select a commit in the graph first." };
  }
  if (conflicts === null) {
    return { enabled: false, reason: "Reading the in-progress operation…" };
  }
  if (conflicts.operation !== undefined) {
    return {
      enabled: false,
      reason: `A ${conflictOperationLabel(conflicts.operation)} is in progress; finish or abort it in the Merge surface first.`,
    };
  }
  return {
    enabled: true,
    reason: `Create a new commit that undoes ${selected.slice(0, 7)}; history is never rewritten.`,
  };
}

/** The revert confirmation dialog's title. */
export function revertConfirmTitle(short: string): string {
  return `Revert commit ${short}?`;
}

/** The revert confirmation dialog's body (never claims a rewrite). */
export function revertConfirmBody(short: string): string {
  return `Create a new commit that undoes ${short}? The original commit is kept and nothing is forced; a conflict opens in the Merge surface.`;
}

/** The note a settled revert leaves in the History panel. */
export function revertResultNote(response: GitRevertResponse): string {
  if (response.state === "completed") {
    const head = response.head === undefined ? "" : ` as ${response.head.slice(0, 7)}`;
    return `Reverted${head}: ${response.summary}`;
  }
  if (response.conflicts === 0) {
    return `Revert stopped with the revert still in progress (no conflicted files): ${response.summary}`;
  }
  const files = response.conflicts === 1 ? "file" : "files";
  return `Revert stopped on ${response.conflicts} conflicted ${files}. Resolve them in the Merge surface, then continue or abort. ${response.summary}`;
}

/** True when a revert left a conflict the Merge surface must resolve. */
export function revertConflicted(response: GitRevertResponse | null): boolean {
  return response !== null && response.state === "conflicted";
}

// ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ─────────────────────

/** One tag row the panel paints (local rows first, then one remote's rows). */
export interface TagRow {
  /** Stable key (`local:<name>` / `remote:<remote>:<name>`). */
  key: string;
  /** The tag name. */
  name: string;
  /** The object the tag resolves to. */
  target: string;
  /** The abbreviated target. */
  short: string;
  /** The car date (RFC 3339); null for a remote row, whose date is not observable without a fetch. */
  date: string | null;
  /** True for an annotated tag. */
  annotated: boolean;
  /** The annotation subject line, when present. */
  subject: string | null;
  /** The remote name for a remote row, null for a local row. */
  remote: string | null;
  /** The row's accessible label. */
  label: string;
}

/** Flatten the engine's tag listing into rows. */
export function tagRows(tags: GitTagsResponse | null): TagRow[] {
  if (tags === null) {
    return [];
  }
  const rows: TagRow[] = tags.tags.map((tag) => ({
    key: `local:${tag.name}`,
    name: tag.name,
    target: tag.target,
    short: tag.short,
    date: tag.date,
    annotated: tag.annotated,
    subject: tag.subject ?? null,
    remote: null,
    label: localTagLabel(tag),
  }));
  for (const remote of tags.remote_tags) {
    rows.push({
      key: `remote:${remote.remote}:${remote.name}`,
      name: remote.name,
      target: remote.target,
      short: remote.target.slice(0, 7),
      // A remote listing is `git ls-remote`: it cannot reveal a date without fetching the object.
      date: null,
      annotated: remote.annotated,
      subject: null,
      remote: remote.remote,
      label: `${remote.name} · ${remote.annotated ? "annotated" : "lightweight"} · ${remote.target.slice(0, 7)} · ${remote.remote} (date not observable remotely)`,
    });
  }
  return rows;
}

function localTagLabel(tag: GitTagView): string {
  const kind = tag.annotated ? "annotated" : "lightweight";
  return `${tag.name} · ${kind} · ${tag.short}${tag.subject === undefined ? "" : ` · ${tag.subject}`}`;
}

/** The tag section's header summary. */
export function tagSummary(tags: GitTagsResponse | null): string {
  if (tags === null) {
    return "Loading tags…";
  }
  const local = tags.tags.length;
  const remote = tags.remote === undefined ? "" : ` · ${tags.remote_tags.length} on ${tags.remote}`;
  return `${local} local tag${local === 1 ? "" : "s"}${remote}`;
}

/** The tag-name rules the engine enforces (a client-side hint, not the authority). */
export function tagNameError(name: string): string | null {
  const value = name.trim();
  if (value.length === 0) {
    return "a tag name is required";
  }
  if (value.length > 200) {
    return "tag names are at most 200 characters";
  }
  if (value.startsWith("-") || value.startsWith("/") || value.endsWith("/")) {
    return "a tag name may not start with '-' or '/' or end with '/'";
  }
  if (value.endsWith(".") || value.includes("..") || value.includes("@{") || value.includes("//")) {
    return "a tag name may not contain '..', '@{', '//' or end with '.'";
  }
  if (!/^[A-Za-z0-9._/-]+$/.test(value)) {
    return "tag names may only use letters, digits, '.', '_', '/' and '-'";
  }
  return null;
}

/** Why deleting a tag row is refused before the request is sent (null when it may be sent). */
export function tagDeleteRefusal(row: TagRow): string | null {
  if (row.remote !== null) {
    return "Remote tags are never deleted by this engine; only the local tag can be deleted.";
  }
  return null;
}

/** The note a settled tag create leaves in the panel. */
export function tagCreateNote(created: { tag: { name: string }; annotated: boolean }): string {
  return created.annotated
    ? `Created annotated tag ${created.tag.name}.`
    : `Created lightweight tag ${created.tag.name}.`;
}

/** One worktree row the panel paints. */
export interface WorktreeRow {
  /** Stable key: the absolute path. */
  key: string;
  /** The absolute path. */
  path: string;
  /** The checked-out branch (null when detached). */
  branch: string | null;
  /** The commit id and its abbreviation. */
  head: string;
  short: string;
  /** True for the main worktree / the one this workspace is open in. */
  main: boolean;
  current: boolean;
  locked: boolean;
  prunable: boolean;
  detached: boolean;
  /** The row's accessible label. */
  label: string;
}

/** The engine's worktree listing as rows. */
export function worktreeRows(response: GitWorktreesResponse | null): WorktreeRow[] {
  if (response === null) {
    return [];
  }
  return response.worktrees.map((row) => ({
    key: row.path,
    path: row.path,
    branch: row.branch ?? null,
    head: row.head,
    short: row.short,
    main: row.main,
    current: row.current,
    locked: row.locked,
    prunable: row.prunable,
    detached: row.detached,
    label: worktreeLabel(row),
  }));
}

function worktreeLabel(row: GitWorktreeView): string {
  const markers = [
    row.current ? "current" : "",
    row.main ? "main" : "",
    row.detached ? "detached" : "",
    row.locked ? `locked${row.lock_reason === undefined ? "" : `: ${row.lock_reason}`}` : "",
    row.prunable ? "prunable" : "",
  ]
    .filter((part) => part.length > 0)
    .join(" · ");
  const branch = row.branch ?? "detached";
  return `${branch} · ${row.short}${markers.length === 0 ? "" : ` · ${markers}`} · ${row.path}`;
}

/** The worktree section's header summary. */
export function worktreeSummary(response: GitWorktreesResponse | null): string {
  if (response === null) {
    return "Loading worktrees…";
  }
  const count = response.worktrees.length;
  const root = response.root;
  return `${count} worktree${count === 1 ? "" : "s"} · worktrees root ${root}`;
}

/** Why the remove action is refused before the request is sent (null when it may be sent). */
export function worktreeRemoveGate(row: WorktreeRow): { enabled: boolean; reason: string } {
  if (row.current) {
    return { enabled: false, reason: "This workspace is open in that worktree." };
  }
  if (row.main) {
    return { enabled: false, reason: "The main worktree cannot be removed." };
  }
  if (row.locked) {
    return { enabled: false, reason: "The worktree is locked; unlock it with git first." };
  }
  if (row.prunable) {
    return { enabled: false, reason: "Its directory is already gone; use Prune instead." };
  }
  return { enabled: true, reason: "Remove the worktree (refused if it has uncommitted changes)." };
}

/** Whether an add action may be sent (client-side hint; the engine is the authority). */
export function worktreeAddGate(
  branch: string,
  createBranch: boolean,
): {
  enabled: boolean;
  reason: string;
} {
  const trimmed = branch.trim();
  if (trimmed.length === 0) {
    return { enabled: false, reason: "Name the branch to check out in the new worktree." };
  }
  if (createBranch) {
    const error = branchNameError(trimmed);
    if (error !== null) {
      return { enabled: false, reason: error };
    }
    return { enabled: true, reason: "Create the branch, then check it out in a new worktree." };
  }
  return { enabled: true, reason: "Check out the existing branch in a new worktree." };
}

/** One worktree action's result note. */
export function worktreeActionResultNote(
  action: "add" | "remove" | "prune",
  detail: string,
): string {
  switch (action) {
    case "add":
      return `Added worktree ${detail}.`;
    case "remove":
      return `Removed worktree ${detail}.`;
    case "prune":
      return detail.length === 0 ? "Nothing to prune." : `Pruned: ${detail}`;
  }
}

/** One submodule row the panel paints. */
export interface SubmoduleRow {
  /** Stable key: the repository-relative path. */
  key: string;
  path: string;
  url: string | null;
  pin: string;
  short: string;
  commit: string | null;
  dirty: boolean;
  state: GitSubmoduleStateView;
  branch: string | null;
  /** The row's accessible label. */
  label: string;
}

/** The engine's submodule listing as rows. */
export function submoduleRows(response: GitSubmodulesResponse | null): SubmoduleRow[] {
  if (response === null) {
    return [];
  }
  return response.submodules.map((row) => ({
    key: row.path,
    path: row.path,
    url: row.url ?? null,
    pin: row.pin,
    short: row.short,
    commit: row.commit ?? null,
    dirty: row.dirty,
    state: row.state,
    branch: row.branch ?? null,
    label: submoduleLabel(row),
  }));
}

function submoduleLabel(row: GitSubmoduleView): string {
  const markers = [
    row.state,
    row.dirty ? "dirty" : "",
    row.commit === undefined ? "not checked out" : `at ${row.commit.slice(0, 7)}`,
    row.branch === undefined ? "" : `branch ${row.branch}`,
  ]
    .filter((part) => part.length > 0)
    .join(" · ");
  return `${row.path} · pin ${row.short} · ${markers}`;
}

/** The submodule section's header summary. */
export function submodulesSummary(response: GitSubmodulesResponse | null): string {
  if (response === null) {
    return "Loading submodules…";
  }
  if (!response.available) {
    return "This repository has no .gitmodules, so it has no submodules to manage.";
  }
  const count = response.submodules.length;
  return `${count} submodule${count === 1 ? "" : "s"}`;
}

/** One submodule state, as prose. */
export function submoduleStateLabel(state: GitSubmoduleStateView): string {
  switch (state) {
    case "uninitialized":
      return "not initialized";
    case "initialized":
      return "initialized at its pin";
    case "modified":
      return "modified relative to its pin";
  }
}

/** Whether the submodule actions may be sent (typed unavailable is explained, not hidden). */
export function submoduleActionGate(response: GitSubmodulesResponse | null): {
  enabled: boolean;
  reason: string;
} {
  if (response === null) {
    return { enabled: false, reason: "Loading the submodule listing…" };
  }
  if (!response.available) {
    return {
      enabled: false,
      reason: "The repository has no .gitmodules, so submodule actions are unavailable.",
    };
  }
  return {
    enabled: true,
    reason: "Run git submodule init/update/sync (never forced, no remote tip).",
  };
}

/**
 * Schema revision 45: a submodule action is a durable B3 job. This is the honest one-line answer
 * while it runs (the phase and the fact that the progress log is the job's own output).
 */
export function submoduleJobStartedNote(
  action: GitSubmoduleActionView,
  job: Pick<JobView, "id" | "phase">,
): string {
  const verb = action === "init" ? "init" : action === "update" ? "update" : "sync";
  return `Started submodule ${verb} as job ${job.id} (${job.phase}); progress is the job log.`;
}

/** Whether a submodule job has reached a phase the panel may stop polling. */
export function submoduleJobTerminal(job: Pick<JobView, "phase">): boolean {
  return !["queued", "running"].includes(job.phase);
}

/**
 * The settled submodule job's honest note: its real phase, its exit code or error when it has one,
 * and the sentence that the listing above is the repository's current state. A cancelled, failed or
 * interrupted job never reads as success.
 */
export function submoduleJobResultNote(job: JobView): string {
  const listing = "The listing above is the repository's current state.";
  switch (job.phase) {
    case "succeeded":
      return `Submodule job ${job.id} succeeded${job.exit_code === undefined ? "" : ` (exit ${job.exit_code})`}. ${listing}`;
    case "cancelled":
      return `Submodule job ${job.id} was cancelled; the repository may be partly changed. ${listing}`;
    case "failed":
      return `Submodule job ${job.id} failed${job.exit_code === undefined ? "" : ` (exit ${job.exit_code})`}${
        job.error === undefined ? "" : `: ${job.error}`
      }. ${listing}`;
    case "interrupted":
      return `Submodule job ${job.id} was interrupted, so the work it did is unknown. ${listing}`;
    default:
      return `Submodule job ${job.id} is ${job.phase}. ${listing}`;
  }
}

// ── the status bar's branch control ─────────────────────────────────────────────────────────

/** The status bar's branch view, derived from `git status` (no extra reads). */
export interface BranchStatusView {
  /** The checked-out branch (null on a detached HEAD). */
  branch: string | null;
  /** The upstream ref, when one is configured. */
  upstream: string | null;
  ahead: number;
  behind: number;
  /** True when the work tree or index is not clean. */
  dirty: boolean;
  /** The number of changed paths (`summary.changed + summary.staged + summary.untracked`). */
  changes: number;
  /** The compact status-bar text (`main ↑2 ↓1 ●3`). */
  label: string;
  /** The full described sentence for the control's accessible description. */
  detail: string;
}

/** Build the status-bar branch view from a status response. */
export function branchStatusView(status: GitStatusResponse | null): BranchStatusView {
  if (status === null) {
    return {
      branch: null,
      upstream: null,
      ahead: 0,
      behind: 0,
      dirty: false,
      changes: 0,
      label: "no repository",
      detail: "No git repository is open in this workspace.",
    };
  }
  const branch = status.branch ?? null;
  const upstream = status.upstream ?? null;
  const changes = status.summary.changed + status.summary.staged + status.summary.untracked;
  const dirty = !status.clean;
  const tracking = [
    status.ahead > 0 ? `↑${status.ahead}` : "",
    status.behind > 0 ? `↓${status.behind}` : "",
  ]
    .filter((part) => part.length > 0)
    .join(" ");
  const label = `${branch ?? "detached HEAD"}${tracking.length === 0 ? "" : ` ${tracking}`}${dirty ? ` ●${changes}` : ""}`;
  const detail =
    branch === null
      ? `Detached HEAD${dirty ? `; ${changes} changed path${changes === 1 ? "" : "s"}` : ""}.`
      : `${branch}${upstream === null ? " (no upstream)" : ` tracking ${upstream}`}${status.ahead > 0 ? `, ${status.ahead} ahead` : ""}${status.behind > 0 ? `, ${status.behind} behind` : ""}${dirty ? `; ${changes} changed path${changes === 1 ? "" : "s"}` : "; clean"}.`;
  return {
    branch,
    upstream,
    ahead: status.ahead,
    behind: status.behind,
    dirty,
    changes,
    label,
    detail,
  };
}

/** The local branch rows the status-bar menu offers (the checked-out branch is disabled). */
export function switchableBranchRows(branches: GitBranchesResponse | null): BranchRow[] {
  return branchRows(branches).filter((row) => row.kind === "local");
}

/** Why switching to `row` is refused before the request is sent (null when it may be sent). */
export function branchSwitchRefusal(row: BranchRow): string | null {
  if (row.current) {
    return "This branch is already checked out.";
  }
  return null;
}

// ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ────────────────

/** One conflicted-file row as the Merge surface paints it. */
export interface ConflictRow {
  /** Stable key: the repository-relative path (a path is unmerged once). */
  key: string;
  /** The conflicted file. */
  path: string;
  /** git's mapped unmerged status pair. */
  code: GitConflictCodeView;
  /** The index mode class. */
  kind: GitConflictKindView;
  /** True when a work-tree copy exists. */
  worktreePresent: boolean;
  /** True when this editor may write a resolution for the row. */
  editable: boolean;
  /** Why the row is not editable here (null when it is). */
  refusal: string | null;
  /** The row's aria label. */
  label: string;
}

/** A human label for the unmerged status pair. */
export function conflictCodeLabel(code: GitConflictCodeView): string {
  switch (code) {
    case "both_modified":
      return "both modified";
    case "both_added":
      return "both added";
    case "deleted_by_us":
      return "deleted by us";
    case "deleted_by_them":
      return "deleted by them";
    case "added_by_us":
      return "added by us";
    case "added_by_them":
      return "added by them";
    case "both_deleted":
      return "both deleted";
    case "unknown":
      return "unmerged (unrecognised code)";
  }
}

/** A human label for the index mode class. */
export function conflictKindLabel(kind: GitConflictKindView): string {
  switch (kind) {
    case "text":
      return "text";
    case "symlink":
      return "symlink";
    case "submodule":
      return "submodule";
    case "unknown":
      return "unknown mode";
  }
}

/** Why this editor cannot write a resolution for `row` (null when it can). A known index mode is
 * actionable by choosing a whole side or deleting the path, even when the text editor cannot edit
 * it; only a mode this build does not classify is refused. */
export function conflictEditableRefusal(row: {
  kind: GitConflictKindView;
  worktreePresent: boolean;
}): string | null {
  if (row.kind === "unknown") {
    return "an unrecognised index mode is resolved in the terminal";
  }
  return null;
}

/** The conflicted-file rows of a listing. */
export function conflictRows(listing: GitConflictsResponse | null): ConflictRow[] {
  if (listing === null) {
    return [];
  }
  return listing.files.map((file: GitConflictFileView) => {
    const refusal = conflictEditableRefusal({
      kind: file.kind,
      worktreePresent: file.worktree_present,
    });
    const label = `${file.path} · ${conflictCodeLabel(file.code)}${refusal === null ? "" : ` · ${refusal}`}`;
    return {
      key: file.path,
      path: file.path,
      code: file.code,
      kind: file.kind,
      worktreePresent: file.worktree_present,
      editable: refusal === null,
      refusal,
      label,
    };
  });
}

/** The no-operation wording the surface and its refusals share. */
export const CONFLICT_NO_OPERATION = "No merge, rebase, cherry-pick or git am is in progress.";

/** The Merge surface's header summary. */
export function conflictSummary(listing: GitConflictsResponse | null): string {
  if (listing === null) {
    return "Loading conflicts…";
  }
  if (listing.operation === undefined) {
    return CONFLICT_NO_OPERATION;
  }
  const operation = conflictOperationLabel(listing.operation);
  if (listing.files.length === 0) {
    return `${operation} in progress · no conflicted files remain; continue when ready.`;
  }
  const noun = listing.files.length === 1 ? "file" : "files";
  return `${listing.files.length} conflicted ${noun} · ${operation} in progress${listing.truncated ? " (list truncated)" : ""}`;
}

/** A human label for the operation. */
export function conflictOperationLabel(operation: GitConflictOperationView): string {
  switch (operation) {
    case "merge":
      return "merge";
    case "rebase":
      return "rebase";
    case "cherry_pick":
      return "cherry-pick";
    case "revert":
      return "revert";
    case "am":
      return "git am";
  }
}

/** The operation as the object of a sentence (`the merge`, `the rebase`, … `git am`). */
export function conflictOperationPhrase(operation: GitConflictOperationView): string {
  switch (operation) {
    case "am":
      return "git am";
    default:
      return `the ${conflictOperationLabel(operation)}`;
  }
}

/** The abort menu's label for the operation. */
export function conflictAbortLabel(operation: GitConflictOperationView): string {
  return `Abort ${conflictOperationLabel(operation)}`;
}

/** Why the operation cannot be continued yet (null when it can). */
export function conflictContinueRefusal(listing: GitConflictsResponse | null): string | null {
  if (listing === null) {
    return "Load the conflicts first.";
  }
  if (listing.operation === undefined) {
    return CONFLICT_NO_OPERATION;
  }
  if (listing.files.length > 0) {
    const noun = listing.files.length === 1 ? "file" : "files";
    return `${listing.files.length} conflicted ${noun} still to resolve.`;
  }
  return null;
}

/** How one region's resolution is chosen. */
export type ConflictChoice = "ours" | "theirs" | "both" | "base";

/** The replacement text for `choice` in one region (never invents a missing side). */
export function conflictChoiceText(region: GitConflictRegionView, choice: ConflictChoice): string {
  switch (choice) {
    case "ours":
      return region.ours_text;
    case "theirs":
      return region.theirs_text;
    case "both":
      return `${region.ours_text}${region.theirs_text}`;
    case "base":
      return region.base_text ?? region.ours_text;
  }
}

/** True when `choice` can be applied to the region (base needs a diff3 base). */
export function conflictChoiceAvailable(
  region: GitConflictRegionView,
  choice: ConflictChoice,
): boolean {
  return choice !== "base" || region.base_text !== undefined;
}

/** The per-region choices a fresh load starts with: every region unresolved. */
export function conflictChoicesDefault(
  regions: GitConflictRegionView[],
): Array<ConflictChoice | null> {
  return regions.map(() => null);
}

/** Compose the work-tree text with each region replaced by its chosen side.
 *
 * A `null` choice keeps the original marker block. Offsets are the engine's UTF-16 code-unit
 * offsets, so CRLF terminators, a BOM and a missing trailing newline are preserved exactly.
 */
export function composeConflictResolution(
  worktreeText: string,
  regions: GitConflictRegionView[],
  choices: Array<ConflictChoice | null>,
): string {
  let cursor = 0;
  let out = "";
  for (const [index, region] of regions.entries()) {
    if (region.start < cursor || region.end < region.start || region.end > worktreeText.length) {
      return worktreeText;
    }
    out += worktreeText.slice(cursor, region.start);
    const choice = choices[index] ?? null;
    out +=
      choice === null
        ? worktreeText.slice(region.start, region.end)
        : conflictChoiceText(region, choice);
    cursor = region.end;
  }
  out += worktreeText.slice(cursor);
  return out;
}

/** The number of regions still unresolved (a `null` choice keeps the markers). */
export function conflictUnresolvedRegions(
  regions: GitConflictRegionView[],
  choices: Array<ConflictChoice | null>,
): number {
  return regions.reduce(
    (count, _region, index) =>
      choices[index] === undefined || choices[index] === null ? count + 1 : count,
    0,
  );
}

/** True when a line still starts with a `markerSize`-character conflict start marker. */
export function conflictMarkersRemain(text: string, markerSize = 7): boolean {
  const width = Math.max(1, Math.trunc(markerSize));
  return new RegExp(`^<{${width}}(?: |\\t|$)`, "m").test(text);
}

/** True when the surface may edit this conflict's text. */
export function conflictTextEditable(data: GitConflictDataResponse): boolean {
  return conflictTextRefusal(data) === null;
}

/** Why the text editor cannot edit this conflict (null when it can): a whole-side choice remains. */
export function conflictTextRefusal(data: GitConflictDataResponse): string | null {
  if (data.kind !== "text") {
    return `a ${conflictKindLabel(data.kind)} conflict has no editable text; keep a whole side or delete the path`;
  }
  const worktree = data.worktree;
  if (worktree === undefined) {
    return "the work-tree copy is missing; keep a whole side or delete the path";
  }
  if (worktree.binary) {
    return "the work-tree copy is binary; its text is never decoded — keep a whole side or delete the path";
  }
  if (!worktree.readable) {
    return "the work-tree copy is above the editor's read cap; keep a whole side or delete the path";
  }
  return null;
}

/** Why the resolution cannot be saved yet (null when it can). */
export function conflictSaveRefusal(data: GitConflictDataResponse, text: string): string | null {
  const textRefusal = conflictTextRefusal(data);
  if (textRefusal !== null) {
    return textRefusal;
  }
  if (text.length === 0) {
    return "a resolution cannot be empty; delete the path instead";
  }
  if (conflictMarkersRemain(text, data.marker_size)) {
    return `the resolution still contains a ${data.marker_size}-character conflict marker; choose a side for every region or edit the markers out`;
  }
  // A custom marker size is never trusted blindly: a leftover default seven-character block is
  // suspicious even when the honoured format is longer, so it is refused too.
  if (data.marker_size !== 7 && conflictMarkersRemain(text, 7)) {
    return "the resolution still contains a conflict start marker; choose a side or edit it out";
  }
  return null;
}

/** The note after a successful resolve. */
export function conflictResolvedNote(path: string, remaining: number): string {
  if (remaining === 0) {
    return `Resolved ${path}; no conflicted files remain — continue when ready.`;
  }
  return `Resolved ${path}; ${remaining} conflicted file${remaining === 1 ? "" : "s"} remaining.`;
}

/** The operation phrase the abort/continue notes use. */
export function conflictOperationActionLabel(operation: GitConflictOperationView): string {
  return conflictOperationPhrase(operation);
}

/** A whole-side action's button label. */
export function conflictActionLabel(action: GitConflictActionView): string {
  switch (action) {
    case "keep_ours":
      return "Keep our version";
    case "keep_theirs":
      return "Keep their version";
    case "delete":
      return "Delete path";
  }
}

/** True when the conflict has that stage, so the side can be kept. */
export function conflictCanKeep(data: GitConflictDataResponse, side: "ours" | "theirs"): boolean {
  return side === "ours" ? data.ours !== undefined : data.theirs !== undefined;
}

/** Why a whole-side action cannot run (null when it can); the engine enforces the same rule. */
export function conflictActionRefusal(
  data: GitConflictDataResponse,
  action: GitConflictActionView,
): string | null {
  switch (action) {
    case "keep_ours":
      return data.ours === undefined ? "this conflict has no ours stage to keep" : null;
    case "keep_theirs":
      return data.theirs === undefined ? "this conflict has no theirs stage to keep" : null;
    case "delete":
      return null;
  }
}

/** The whole-side actions the surface offers, with their refusals (null = enabled). */
export function conflictActionChoices(
  data: GitConflictDataResponse,
): Array<{ action: GitConflictActionView; label: string; refusal: string | null }> {
  const actions: GitConflictActionView[] = ["keep_ours", "keep_theirs", "delete"];
  return actions.map((action) => ({
    action,
    label: conflictActionLabel(action),
    refusal: conflictActionRefusal(data, action),
  }));
}

/** One stage's display line, honest about unread and binary content. */
export function conflictSideMeta(side: GitConflictDataResponse["ours"]): string {
  if (side === undefined) {
    return "";
  }
  const size = formatFileSize(side.bytes);
  if (side.mode === "160000") {
    return `${side.mode} · gitlink ${side.oid.slice(0, 12)}…`;
  }
  if (side.mode === "120000") {
    const target = side.target === undefined ? "target is not UTF-8" : `→ ${side.target}`;
    return `${side.mode} · symbolic link ${target}`;
  }
  const digest = side.digest === undefined ? "" : ` · sha256 ${side.digest.slice(0, 12)}…`;
  const content = side.binary ? "binary" : side.readable ? "text" : "not read";
  return `${side.mode} · ${size} · ${content}${digest}`;
}

/** The confirmation a destructive/whole-side action opens: title, body and button words. */
export function conflictActionConfirmation(
  data: GitConflictDataResponse,
  action: GitConflictActionView,
): { title: string; body: string; confirm: string; cancel: string } {
  const what = `${data.path} (${conflictCodeLabel(data.code)}, ${conflictKindLabel(data.kind)})`;
  if (action === "delete") {
    return {
      title: `Delete ${data.path}?`,
      body: `Deleting ${what} removes it from the work tree and stages the removal (git rm). This cannot be undone from codedon.`,
      confirm: "Delete path",
      cancel: "Cancel",
    };
  }
  const side = action === "keep_ours" ? data.ours : data.theirs;
  const word = action === "keep_ours" ? "our" : "their";
  const meta = conflictSideMeta(side);
  return {
    title: `Keep ${word} version of ${data.path}?`,
    body: `Resolving ${what} by keeping ${word} side replaces the work-tree copy with that stage and stages it. ${meta === "" ? "" : `Kept side: ${meta}. `}No content is decoded; git performs the checkout and stage.`,
    confirm: action === "keep_ours" ? "Keep ours" : "Keep theirs",
    cancel: "Cancel",
  };
}

/** The note after a successful whole-side action. */
export function conflictActionNote(
  path: string,
  action: GitConflictActionView,
  remaining: number,
): string {
  const verb =
    action === "delete"
      ? `Deleted ${path}`
      : action === "keep_ours"
        ? `Kept our version of ${path}`
        : `Kept their version of ${path}`;
  if (remaining === 0) {
    return `${verb}; no conflicted files remain — continue when ready.`;
  }
  return `${verb}; ${remaining} conflicted file${remaining === 1 ? "" : "s"} remaining.`;
}

/** One read-only side pane's text (a missing stage is stated, never shown as empty). */
export function conflictSidePaneText(
  data: GitConflictDataResponse,
  side: "base" | "ours" | "theirs",
): string {
  const value = data[side];
  if (value === undefined) {
    return `(no ${side} stage)`;
  }
  if (data.kind === "symlink") {
    return value.target === undefined
      ? `(symbolic link; the target is not UTF-8 — mode ${value.mode})`
      : `symbolic link → ${value.target}`;
  }
  if (data.kind === "submodule") {
    return `(submodule gitlink → ${value.oid})`;
  }
  if (value.binary) {
    const digest = value.digest === undefined ? "" : ` · sha256 ${value.digest.slice(0, 16)}…`;
    return `(binary: ${formatFileSize(value.bytes)}${digest})`;
  }
  if (!value.readable) {
    return `(not read: ${formatFileSize(value.bytes)})`;
  }
  return value.text;
}

/** A stated note about the read or the marker fallback (null when there is nothing to say). */
export function conflictMarkerNoteText(data: GitConflictDataResponse): string | null {
  const parts: string[] = [];
  if (data.marker_attribute !== undefined) {
    parts.push(
      `conflict-marker-size=${data.marker_attribute} (${data.marker_size}-character markers)`,
    );
  }
  if (data.merge_attribute !== undefined) {
    parts.push(`merge=${data.merge_attribute}`);
  }
  if (data.marker_note !== undefined) {
    parts.push(data.marker_note);
  }
  if (data.note !== undefined) {
    parts.push(data.note);
  }
  return parts.length === 0 ? null : parts.join(" · ");
}

/** The three-way pane labels the Merge surface renders. */
export function conflictRegionLabel(region: GitConflictRegionView): string {
  return `Conflict ${region.index + 1} · lines ${region.start_line}–${region.end_line}`;
}
