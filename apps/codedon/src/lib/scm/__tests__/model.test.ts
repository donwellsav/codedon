/**
 * The SCM view-model's unit suite (phase B8.1).
 *
 * These are the rules the SCM panel paints and the keyboard obeys; the Playwright spec proves the
 * same rules through the real bundle. Fixtures are minimal wire-shaped objects (the generated
 * bindings are the source of truth; the casts keep the tests readable).
 */
import { describe, expect, it } from "vitest";

import type { GitBlameResponse } from "../../api/generated/GitBlameResponse";
import type { GitBranchesResponse } from "../../api/generated/GitBranchesResponse";
import type { GitCommitDetailResponse } from "../../api/generated/GitCommitDetailResponse";
import type { GitHistoryResponse } from "../../api/generated/GitHistoryResponse";
import type { GitRemotesResponse } from "../../api/generated/GitRemotesResponse";
import type { GitDiffResponse } from "../../api/generated/GitDiffResponse";
import type { GitHunkFileView } from "../../api/generated/GitHunkFileView";
import type { GitHunkView } from "../../api/generated/GitHunkView";
import type { GitHunksResponse } from "../../api/generated/GitHunksResponse";
import type { GitStatusResponse } from "../../api/generated/GitStatusResponse";
import type { JobView } from "../../api/generated/JobView";
import {
  attributionLabel,
  attributionSummary,
  branchLabel,
  branchNameError,
  branchRowLabel,
  changesSummary,
  commitGate,
  commitRowLabel,
  commitSummary,
  decisionFailurePlan,
  decisionFor,
  decisionNote,
  discardLinesConfirmation,
  diffIsDisplayable,
  diffRows,
  encodingLabel,
  fileStats,
  formatFileSize,
  groupStatus,
  hunkDiffRows,
  hunkRowView,
  hunkRows,
  infoRows,
  lineDecisionFor,
  lineDecisionNote,
  lineIsSelectable,
  lineSelectionKey,
  lineSelectionLabel,
  outlineRowLabel,
  outlineRowsFromGit,
  outlineSourceLabel,
  activeFilePath,
  blameRowLabel,
  blameRows,
  blameSummary,
  branchDeleteRefusal,
  branchDialogTitle,
  branchRows,
  branchStatusView,
  branchSwitchRefusal,
  branchUpstreamRefusal,
  branchesSummary,
  commitBodyText,
  commitDetailTitle,
  commitFileLabel,
  historyLaneCount,
  historyRowLabel,
  historyRows,
  historySummary,
  laneColor,
  nextHistoryLimit,
  refLabel,
  relativeAge,
  remoteFailurePlan,
  remoteGate,
  remoteJobCancelGate,
  remoteJobPhaseNote,
  remoteJobResultNote,
  remoteJobRetryGate,
  remoteResultNote,
  remoteRowLabel,
  remoteStepLines,
  remotesSummary,
  resolveLineSelection,
  selectLineRange,
  selectWholeHunk,
  selectedLineCount,
  statusGlyph,
  submoduleActionGate,
  submoduleJobResultNote,
  submoduleJobStartedNote,
  submoduleJobTerminal,
  submoduleRows,
  submoduleStateLabel,
  submodulesSummary,
  switchableBranchRows,
  tagCreateNote,
  tagDeleteRefusal,
  tagNameError,
  tagRows,
  tagSummary,
  toggleLineSelection,
  truncationNotes,
  worktreeAddGate,
  worktreeActionResultNote,
  worktreeRemoveGate,
  worktreeRows,
  worktreeSummary,
  composeConflictResolution,
  conflictAbortLabel,
  conflictActionChoices,
  conflictActionConfirmation,
  conflictActionNote,
  conflictActionRefusal,
  conflictChoicesDefault,
  conflictChoiceAvailable,
  conflictCodeLabel,
  conflictContinueRefusal,
  conflictEditableRefusal,
  conflictKindLabel,
  conflictMarkerNoteText,
  conflictMarkersRemain,
  conflictOperationLabel,
  conflictOperationPhrase,
  conflictResolvedNote,
  conflictRows,
  conflictSaveRefusal,
  conflictSideMeta,
  conflictSidePaneText,
  conflictSummary,
  conflictTextEditable,
  conflictTextRefusal,
  conflictUnresolvedRegions,
  CONFLICT_NO_OPERATION,
  START_OPERATION_KINDS,
  revertConfirmBody,
  revertConfirmTitle,
  revertConflicted,
  revertGate,
  revertResultNote,
  startOperationActionLabel,
  startOperationButtonLabel,
  startOperationConflicted,
  startOperationGate,
  startOperationLabel,
  startOperationRefusal,
  startOperationResultNote,
  startOperationTitle,
  startOperationsRefusal,
} from "../model";
import type { GitOperationResponse } from "../../api/generated/GitOperationResponse";
import type { GitRevertResponse } from "../../api/generated/GitRevertResponse";
import type { GitTagsResponse } from "../../api/generated/GitTagsResponse";
import type { GitWorktreesResponse } from "../../api/generated/GitWorktreesResponse";
import type { GitSubmodulesResponse } from "../../api/generated/GitSubmodulesResponse";
import type { GitConflictDataResponse } from "../../api/generated/GitConflictDataResponse";
import type { GitConflictsResponse } from "../../api/generated/GitConflictsResponse";

const DIGEST = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

function status(): GitStatusResponse {
  return {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    branch: "main",
    upstream: "origin/main",
    ahead: 2,
    behind: 1,
    clean: false,
    files: [
      { path: "src/lib.rs", status: "modified", staged: true },
      { path: "README.md", status: "modified", staged: false },
      { path: "notes/new.txt", status: "untracked", staged: false },
      { path: "old/name.rs", old_path: "old/name.rs", status: "renamed", staged: true },
      { path: "ignored.log", status: "ignored", staged: false },
    ],
    summary: { changed: 3, staged: 2, untracked: 1 },
    state_sha256: DIGEST,
    staged_sha256: DIGEST,
  } as GitStatusResponse;
}

function hunk(): GitHunkView {
  return {
    id: "a".repeat(40),
    header: "@@ -1,2 +1,3 @@ fn main()",
    old_start: 1,
    old_lines: 2,
    new_start: 1,
    new_lines: 3,
    lines: [
      { kind: "context", text: "fn main() {", no_newline: false },
      { kind: "removed", text: "    old();", no_newline: false },
      { kind: "added", text: "    new();", no_newline: false },
      { kind: "added", text: "}", no_newline: true },
    ],
  };
}

function file(overrides: Partial<GitHunkFileView> = {}): GitHunkFileView {
  return {
    path: "README.md",
    status: "modified",
    staged: false,
    added: 2,
    removed: 1,
    binary: false,
    truncated: false,
    base_sha256: DIGEST,
    hunks: [hunk()],
    ...overrides,
  } as GitHunkFileView;
}

function listing(): GitHunksResponse {
  return {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    branch: "main",
    files: [file(), file({ staged: true, path: "src/lib.rs" })],
    total_hunks: 2,
    files_total: 2,
    files_truncated: false,
    hunks_truncated: false,
    limits: { files: 500, hunks: 2_000, patch_bytes: 524_288 },
    attribution: { source: "heuristic", rows: 1, note: "a hint, not proof" },
    generated_at: "2026-12-02T11:41:42.123Z",
  } as GitHunksResponse;
}

describe("the status groups and glyphs", () => {
  it("splits staged, changes and untracked, and hides ignored rows", () => {
    const groups = groupStatus(status());
    expect(groups.staged.map((row) => row.path)).toEqual(["old/name.rs", "src/lib.rs"]);
    expect(groups.changes.map((row) => row.path)).toEqual(["README.md"]);
    expect(groups.untracked.map((row) => row.path)).toEqual(["notes/new.txt"]);
    expect(groups.counts).toEqual({ staged: 2, changes: 1, untracked: 1 });
  });

  it("uses the old product's single-letter glyphs", () => {
    expect(statusGlyph("added")).toEqual({ glyph: "A", label: "added" });
    expect(statusGlyph("modified")).toEqual({ glyph: "M", label: "modified" });
    expect(statusGlyph("deleted")).toEqual({ glyph: "D", label: "deleted" });
    expect(statusGlyph("renamed")).toEqual({ glyph: "R", label: "renamed" });
    expect(statusGlyph("untracked")).toEqual({ glyph: "?", label: "untracked" });
    expect(statusGlyph("unmerged")).toEqual({ glyph: "U", label: "unmerged" });
  });

  it("states a detached HEAD instead of painting nothing", () => {
    const detached = { ...status(), branch: undefined };
    expect(branchLabel(detached as GitStatusResponse, null)).toBe("detached HEAD");
    expect(branchLabel(null, null)).toBe("no repository");
    expect(branchLabel(status(), null)).toBe("main → origin/main ↑2 ↓1");
  });

  it("writes the count line", () => {
    expect(changesSummary(groupStatus(status()))).toBe("2 staged · 1 change · 1 untracked");
  });
});

describe("the hunk action table", () => {
  it("offers stage and discard on the work-tree side, unstage on the index side", () => {
    const unstaged = hunkRowView(file());
    expect(unstaged.canStage).toBe(true);
    expect(unstaged.canDiscard).toBe(true);
    expect(unstaged.canUnstage).toBe(false);
    const staged = hunkRowView(file({ staged: true }));
    expect(staged.canStage).toBe(false);
    expect(staged.canUnstage).toBe(true);
    expect(staged.canDiscard).toBe(false);
  });

  it("offers no hunk actions for binary, cut or unmerged rows and says why", () => {
    expect(hunkRowView(file({ binary: true })).note).toContain("binary");
    expect(hunkRowView(file({ truncated: true })).note).toContain("patch cut");
    expect(hunkRowView(file({ status: "unmerged" })).note).toContain("merge conflict");
    const binary = hunkRowView(file({ binary: true }));
    expect(binary.canStage || binary.canUnstage || binary.canDiscard).toBe(false);
  });

  it("sorts the rows by path and puts the work-tree side first", () => {
    const rows = hunkRows(listing());
    expect(rows.map((row) => `${row.file.path}:${row.file.staged ? "index" : "worktree"}`)).toEqual(
      ["README.md:worktree", "src/lib.rs:index"],
    );
  });

  it("maps S/U/D and refuses the wrong side with an explanation", () => {
    const unstaged = hunkRowView(file());
    const staged = hunkRowView(file({ staged: true }));
    expect(decisionFor(unstaged, "S").decision).toBe("stage");
    expect(decisionFor(unstaged, "D").decision).toBe("discard");
    expect(decisionFor(unstaged, "U").decision).toBeNull();
    expect(decisionFor(unstaged, "U").refusal).toContain("unstaged");
    expect(decisionFor(staged, "U").decision).toBe("unstage");
    expect(decisionFor(staged, "S").refusal).toContain("already staged");
    expect(decisionFor(staged, "D").refusal).toContain("unstage it first");
  });

  it("refetches after stale/conflict refusals and never after binary/cut refusals", () => {
    expect(decisionFailurePlan("git_stale", "changed").refresh).toBe(true);
    expect(decisionFailurePlan("git_hunk_conflict", "changed").refresh).toBe(true);
    expect(decisionFailurePlan("binary_file", "binary").refresh).toBe(false);
    expect(decisionFailurePlan("git_patch_too_large", "cut").refresh).toBe(false);
    expect(decisionFailurePlan("git_invalid_hunk", "gone").note).toContain("refreshed");
  });

  it("reports already-staged as a no-op, never as a success", () => {
    expect(decisionNote("stage", false, true)).toContain("already staged");
    expect(decisionNote("stage", true, false)).toBe("hunk staged");
    expect(decisionNote("discard", true, false)).toContain("discarded");
  });
});

describe("the unified diff", () => {
  it("numbers both gutters from the hunk's coordinates", () => {
    const rows = hunkDiffRows(hunk());
    expect(rows.map((row) => `${row.oldLine ?? "-"}/${row.newLine ?? "-"}`)).toEqual([
      "1/1",
      "2/-",
      "-/2",
      "-/3",
    ]);
    expect(rows[3]?.noNewline).toBe(true);
  });

  it("flattens a file diff and reports its stat", () => {
    const diff = {
      workspace: "ws-1",
      path: "README.md",
      staged: false,
      patch: "@@ -1 +1 @@\n-a\n+b\n",
      binary: false,
      truncated: false,
      bytes: 20,
      base_sha256: DIGEST,
      hunks: [hunk()],
    } as unknown as GitDiffResponse;
    expect(diffRows(diff)).toHaveLength(4);
    expect(diffIsDisplayable(diff)).toBe(true);
    expect(diffIsDisplayable({ ...diff, binary: true })).toBe(false);
    expect(fileStats(file())).toBe("+2 −1");
  });
});

describe("the commit box and branch rules", () => {
  it("disables Commit without a message or staged changes", () => {
    expect(commitGate(status(), "", false).enabled).toBe(false);
    expect(commitGate(status(), "   ", false).reason).toContain("message");
    const empty = { ...status(), files: [{ path: "a", status: "modified", staged: false }] };
    expect(commitGate(empty as GitStatusResponse, "msg", false).enabled).toBe(false);
    expect(commitGate(empty as GitStatusResponse, "msg", true).enabled).toBe(true);
    expect(commitGate(status(), "msg", false).enabled).toBe(true);
  });

  it("refuses an over-long message", () => {
    expect(commitGate(status(), "x".repeat(20_001), false).enabled).toBe(false);
    expect(commitSummary("subject\n\nbody")).toBe("subject");
  });

  it("validates branch names the way the engine does", () => {
    expect(branchNameError("feature/scm")).toBeNull();
    expect(branchNameError("")).toContain("required");
    expect(branchNameError("bad branch")).toContain("may only use");
    expect(branchNameError("../escape")).toContain("starts with");
    expect(branchNameError("a..b")).toContain("'..'");
    expect(branchNameError("x".repeat(201))).toContain("200");
  });

  it("labels branches and commits", () => {
    expect(branchRowLabel({ name: "main", ahead: 2, behind: 0, current: true })).toBe(
      "main ↑2 · current",
    );
    expect(
      commitRowLabel({
        sha: "d".repeat(40),
        short: "ddddddd",
        author: "Codedon Test",
        date: "2026-12-02T11:41:42+00:00",
        subject: "fix the header split",
      }),
    ).toBe("ddddddd · fix the header split · Codedon Test");
  });
});

describe("the attribution surface", () => {
  it("labels the heuristic, its confidence and its source", () => {
    const attributed = file({
      agent_session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
      agent_session_confidence: "likely",
      agent_session_source: "tool_call",
      agent_session_at: "2026-12-02T11:41:42.123Z",
    });
    expect(attributionLabel(attributed)).toContain("heuristic, not proof");
    expect(attributionLabel(attributed)).toContain("likely");
    expect(attributionLabel(attributed)).toContain("tool_call");
    expect(attributionLabel(file())).toBeNull();
    expect(attributionSummary(listing())).toContain("1 file is linked");
    expect(attributionSummary(null)).toBe("");
  });

  it("reports truncation instead of implying completeness", () => {
    const cut = { ...listing(), files_truncated: true, files_total: 900, hunks_truncated: true };
    expect(truncationNotes(cut as GitHunksResponse)).toEqual([
      "showing 2 of 900 files (cap 500)",
      "hunk list cut at 2000 hunks",
    ]);
    expect(truncationNotes(null)).toEqual([]);
  });

  it("keeps the branch list typed", () => {
    const branches = {
      workspace: "ws-1",
      current: "main",
      locals: [
        { name: "main", ahead: 0, behind: 0, current: true },
        { name: "feature", ahead: 1, behind: 2, current: false },
      ],
    } as GitBranchesResponse;
    expect(branches.locals.map(branchRowLabel)).toEqual(["main · current", "feature ↑1 ↓2"]);
  });
});

describe("the per-line selection", () => {
  it("toggles, ranges and selects a whole hunk without touching context lines", () => {
    const view = hunk();
    const rowKey = "worktree:README.md";
    let selection = new Set<string>();
    selection = toggleLineSelection(selection, lineSelectionKey(rowKey, view.id, 2));
    expect([...selection]).toHaveLength(1);
    selection = toggleLineSelection(selection, lineSelectionKey(rowKey, view.id, 2));
    expect(selection.size).toBe(0);
    // A range from the removed line to the last added line selects both changed lines only.
    selection = selectLineRange(selection, rowKey, view, 1, 3);
    expect(selection.size).toBe(3);
    expect(selection.has(lineSelectionKey(rowKey, view.id, 0))).toBe(false);
    selection = selectWholeHunk(selection, rowKey, view, false);
    expect(selection.size).toBe(0);
    selection = selectWholeHunk(selection, rowKey, view, true);
    expect(selection.size).toBe(3);
    expect(selectedLineCount(selection)).toBe(3);
    expect(lineSelectionLabel(view, 2)).toContain("Select added line 3");
    expect(lineIsSelectable(view.lines[0]!)).toBe(false);
    expect(lineIsSelectable(view.lines[2]!)).toBe(true);
  });

  it("resolves the wire selection with the row's path, side and stale guard", () => {
    const rows = hunkRows(listing());
    const row = rows[0]!;
    const view = row.hunks[0]!;
    let selection = new Set<string>();
    selection = selectWholeHunk(selection, row.key, view, true);
    const resolved = resolveLineSelection(rows, selection);
    expect(resolved.refusal).toBeNull();
    expect(resolved.wire?.path).toBe("README.md");
    expect(resolved.wire?.staged).toBe(false);
    expect(resolved.wire?.baseSha256).toBe(DIGEST);
    expect(resolved.wire?.selection).toEqual([{ hunk_id: view.id, lines: [1, 2, 3] }]);
    expect(resolveLineSelection(rows, new Set()).refusal).toContain("at least one");
    // A selection spanning two rows is refused: a request names one file and side.
    const stagedRow = rows[1]!;
    const spanning = new Set([
      lineSelectionKey(row.key, view.id, 2),
      lineSelectionKey(stagedRow.key, stagedRow.hunks[0]!.id, 2),
    ]);
    expect(resolveLineSelection(rows, spanning).refusal).toContain("one file and side");
  });

  it("maps the aggregate to the decision the selected side allows", () => {
    const rows = hunkRows(listing());
    const worktree = rows[0]!;
    const staged = rows[1]!;
    let worktreeSelection = new Set<string>();
    worktreeSelection = selectWholeHunk(worktreeSelection, worktree.key, worktree.hunks[0]!, true);
    expect(lineDecisionFor(rows, worktreeSelection, "stage").decision).toBe("stage");
    expect(lineDecisionFor(rows, worktreeSelection, "discard").decision).toBe("discard");
    expect(lineDecisionFor(rows, worktreeSelection, "unstage").refusal).toContain("unstaged");
    let stagedSelection = new Set<string>();
    stagedSelection = selectWholeHunk(stagedSelection, staged.key, staged.hunks[0]!, true);
    expect(lineDecisionFor(rows, stagedSelection, "unstage").decision).toBe("unstage");
    expect(lineDecisionFor(rows, stagedSelection, "stage").refusal).toContain("already staged");
    expect(lineDecisionFor(rows, stagedSelection, "discard").refusal).toContain("unstage");
    expect(lineDecisionNote("stage", 2)).toBe("staged 2 lines");
    expect(lineDecisionNote("discard", 1)).toBe("discarded 1 line from the work tree");
    expect(discardLinesConfirmation(2).title).toBe("Discard 2 selected lines?");
    expect(discardLinesConfirmation(1).confirm).toBe("Discard 1 line");
  });
});

describe("the Info/Outline inspector", () => {
  it("renders every Info field, including the staged/unstaged split", () => {
    const rows = infoRows({
      workspace: "ws-1",
      path: "src/lib.rs",
      status: "modified",
      language: "rust",
      size: 2048,
      binary: false,
      encoding: "utf8",
      staged: { changed: true, status: "modified", added: 2, removed: 1 },
      unstaged: { changed: false, status: "unknown", added: 0, removed: 0 },
    });
    expect(rows.map((row) => row.label)).toEqual([
      "Path",
      "Status",
      "Language",
      "Size",
      "Lines",
      "Encoding",
      "Binary",
      "Staged",
      "Unstaged",
    ]);
    expect(rows.find((row) => row.label === "Size")?.value).toBe("2.0 KiB");
    expect(rows.find((row) => row.label === "Encoding")?.value).toBe("UTF-8");
    expect(rows.find((row) => row.label === "Lines")?.value).toBe("+2 −1");
    expect(rows.find((row) => row.label === "Staged")?.value).toBe("+2 −1");
    expect(rows.find((row) => row.label === "Unstaged")?.value).toBe("unchanged");
    expect(formatFileSize(512)).toBe("512 B");
    expect(formatFileSize(3 * 1024 * 1024)).toBe("3.0 MiB");
    expect(encodingLabel("absent")).toContain("deleted");
  });

  it("projects the tree-sitter outline and labels its source and rows", () => {
    const rows = outlineRowsFromGit({
      workspace: "ws-1",
      path: "src/lib.rs",
      symbols: [
        { name: "Record", kind: "struct", line: 10, level: 0 },
        { name: "parse", kind: "method", container: "Record", line: 12, level: 1 },
      ],
      source: "tree_sitter",
      truncated: false,
    });
    expect(rows).toHaveLength(2);
    expect(rows[1]).toEqual({
      name: "parse",
      kind: "method",
      line: 12,
      level: 1,
      container: "Record",
    });
    expect(outlineRowLabel(rows[1]!)).toBe("parse · method in Record · line 12");
    expect(outlineSourceLabel("lsp")).toBe("language server");
    expect(outlineSourceLabel("tree_sitter")).toBe("tree-sitter fallback");
  });
});

describe("the History surface's view-model", () => {
  const history: GitHistoryResponse = {
    workspace: "ws-1",
    branch: "main",
    commits: [
      {
        sha: "a".repeat(40),
        short: "aaaaaaa",
        parents: ["b".repeat(40), "c".repeat(40)],
        refs: ["HEAD -> main", "origin/main"],
        author: "Codedon Test",
        author_email: "test@example.invalid",
        author_time: "2026-12-02T11:41:42.000Z",
        subject: "merge side",
        lane: 0,
      },
      {
        sha: "b".repeat(40),
        short: "bbbbbbb",
        parents: ["d".repeat(40)],
        refs: [],
        author: "Codedon Test",
        author_email: "test@example.invalid",
        author_time: "2026-12-01T11:41:42.000Z",
        subject: "main work",
        lane: 1,
      },
    ],
    edges: [{ from: 0, to: 1 }, { from: 0 }, { from: 1 }],
    lanes: 2,
    truncated: true,
  };

  it("projects edges into parent rows and off-page stubs", () => {
    const rows = historyRows(history);
    expect(rows[0]!.parentRows).toEqual([1]);
    expect(rows[0]!.hasOffPageParent).toBe(true);
    expect(rows[1]!.parentRows).toEqual([]);
    expect(rows[1]!.hasOffPageParent).toBe(true);
    expect(historyLaneCount(history)).toBe(2);
    expect(historyLaneCount({ ...history, lanes: 0 })).toBe(1);
  });

  it("summarises the page, the refs and the relative ages", () => {
    const now = Date.parse("2026-12-03T11:41:42.000Z");
    expect(historySummary(history)).toBe("2 commits on main (more available)");
    expect(historySummary(null)).toBe("Loading history…");
    expect(historySummary({ ...history, commits: [], truncated: false })).toBe("No commits yet.");
    expect(relativeAge("2026-12-02T11:41:42.000Z", now)).toBe("1d ago");
    expect(relativeAge("not a date")).toBe("unknown");
    expect(refLabel("HEAD -> main")).toBe("main");
    expect(refLabel("origin/main")).toBe("origin/main");
    expect(historyRowLabel(history.commits[0]!, now)).toBe(
      "aaaaaaa · merge side · Codedon Test, 1d ago · main, origin/main",
    );
    expect(nextHistoryLimit(50)).toBe(100);
    expect(nextHistoryLimit(400)).toBe(500);
    expect(laneColor(0)).toBe("var(--cd-scm-lane-1)");
    expect(laneColor(8)).toBe("var(--cd-scm-lane-1)");
  });

  it("labels the commit detail and its files", () => {
    const detail: GitCommitDetailResponse = {
      workspace: "ws-1",
      sha: "a".repeat(40),
      short: "aaaaaaa",
      parents: ["b".repeat(40)],
      refs: [],
      author: "Codedon Test",
      author_email: "test@example.invalid",
      author_time: "2026-12-02T11:41:42.000Z",
      subject: "fix the header split",
      body: "",
      files: [
        {
          path: "src/lib.rs",
          old_path: "src/old.rs",
          status: "renamed",
          added: 3,
          removed: 1,
          binary: false,
        },
      ],
      files_truncated: false,
      files_skipped: 0,
    };
    expect(commitDetailTitle(detail)).toBe("aaaaaaa · fix the header split");
    expect(commitBodyText(detail)).toBe("(no message body)");
    expect(commitFileLabel(detail.files[0]!)).toBe("renamed src/lib.rs (from src/old.rs) · +3 −1");
  });
});

describe("the Blame surface's view-model", () => {
  const blame: GitBlameResponse = {
    workspace: "ws-1",
    path: "README.md",
    lines: [
      {
        line: 1,
        commit: "a".repeat(40),
        short: "aaaaaaa",
        author: "Codedon Test",
        author_time: "2026-12-02T11:41:42.000Z",
        summary: "initial",
        boundary: true,
      },
      {
        line: 2,
        commit: "b".repeat(40),
        short: "bbbbbbb",
        author: "Someone Else",
        author_time: "2026-12-03T11:41:42.000Z",
        summary: "second",
        boundary: false,
      },
    ],
    total_lines: 2,
    truncated: false,
    binary: false,
  };

  it("weights rows by commit distance and labels them", () => {
    const now = Date.parse("2026-12-03T11:41:42.000Z");
    const rows = blameRows(blame, now);
    expect(rows[0]!.weight).toBe(1);
    expect(rows[1]!.weight).toBe(0.5);
    expect(rows[1]!.age).toBe("just now");
    expect(blameRowLabel(rows[0]!)).toBe(
      "line 1: aaaaaaa Codedon Test, 1d ago — initial (boundary commit)",
    );
    expect(blameSummary(blame)).toBe("2 lines · 2 authors");
    expect(blameSummary(null)).toBe("Loading blame…");
    expect(blameSummary({ ...blame, binary: true, lines: [] })).toBe(
      "This file is binary; there are no text lines to blame.",
    );
    expect(blameSummary({ ...blame, truncated: true })).toBe(
      "2 lines · 2 authors (first 5,000 rows)",
    );
  });

  it("derives the open file from the active tab id", () => {
    expect(activeFilePath("ws-1:src/lib.rs")).toBe("src/lib.rs");
    expect(activeFilePath("ws-1:")).toBe(null);
    expect(activeFilePath("nostring")).toBe(null);
    expect(activeFilePath(null)).toBe(null);
  });
});

describe("the Remote surface's view-model", () => {
  const remotes: GitRemotesResponse = {
    workspace: "ws-1",
    current: "main",
    remotes: [
      {
        name: "origin",
        url: "https://example.test/org/repo.git",
        upstream: "origin/main",
        ahead: 2,
        behind: 0,
        tracking: ["origin/main"],
      },
    ],
  };

  it("gates each verb with an explicit reason", () => {
    expect(remoteGate(null, "fetch").enabled).toBe(false);
    const noRemote = remoteGate({ ...remotes, remotes: [] }, "fetch");
    expect(noRemote.enabled).toBe(false);
    expect(noRemote.reason).toContain("no remote");
    expect(remoteGate(remotes, "fetch").enabled).toBe(true);
    expect(remoteGate(remotes, "pull").enabled).toBe(true);
    expect(remoteGate(remotes, "push").enabled).toBe(true);
    const detached = remoteGate({ ...remotes, current: undefined }, "pull");
    expect(detached.enabled).toBe(false);
    expect(detached.reason).toContain("detached");
    const noUpstream = remoteGate(
      { ...remotes, remotes: [{ ...remotes.remotes[0]!, upstream: undefined }] },
      "pull",
    );
    expect(noUpstream.enabled).toBe(false);
    expect(noUpstream.reason).toContain("no upstream");
    const behind = remoteGate(
      { ...remotes, remotes: [{ ...remotes.remotes[0]!, behind: 3 }] },
      "push",
    );
    expect(behind.enabled).toBe(false);
    expect(behind.reason).toContain("never forced");
  });

  it("labels remotes, outcomes and step lines", () => {
    expect(remoteRowLabel(remotes.remotes[0]!)).toBe(
      "origin · https://example.test/org/repo.git · origin/main ↑2 ↓0",
    );
    expect(remotesSummary(remotes)).toBe("1 remote · main");
    expect(remotesSummary({ ...remotes, remotes: [] })).toBe("No remotes configured.");
    expect(
      remoteResultNote({
        workspace: "ws-1",
        operation: "push",
        remote: "origin",
        branch: "main",
        ahead: 2,
        behind: 0,
        up_to_date: true,
        updated: false,
        steps: [],
        steps_truncated: false,
        duration_ms: 812,
      }),
    ).toBe("push: origin main — already up to date (812 ms).");
    expect(
      remoteStepLines({
        workspace: "ws-1",
        operation: "fetch",
        remote: "origin",
        ahead: 0,
        behind: 0,
        up_to_date: false,
        updated: true,
        steps: [{ stage: "fetch", line: "From example.test" }],
        steps_truncated: true,
        duration_ms: 5,
      }),
    ).toEqual([
      "fetch: From example.test",
      "… more output was produced than the 200-line cap keeps.",
    ]);
  });

  it("explains every typed refusal the verbs can produce", () => {
    const auth = remoteFailurePlan("git_auth_failed", "boom");
    expect(auth.title).toBe("Authentication failed");
    expect(auth.body).toContain("never prompts");
    expect(remoteFailurePlan("git_diverged", "").title).toBe("Diverged");
    expect(remoteFailurePlan("git_non_fast_forward", "").title).toBe("Not a fast-forward");
    expect(remoteFailurePlan("git_no_upstream", "").title).toBe("No upstream");
    expect(remoteFailurePlan("git_no_remote", "").title).toBe("No remote");
    expect(remoteFailurePlan("git_detached_head", "").title).toBe("Detached HEAD");
    const unknown = remoteFailurePlan("something_else", "the engine said no");
    expect(unknown.title).toBe("Remote operation failed");
    expect(unknown.body).toBe("the engine said no");
  });
});

describe("the remote jobs and branch management", () => {
  function job(overrides: Partial<JobView> = {}): JobView {
    return {
      id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      kind: "git",
      label: "git fetch origin",
      phase: "running",
      cancel_requested: false,
      argv: ["git", "fetch", "--prune", "origin"],
      argv_redacted: false,
      cwd: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      env_names: ["GIT_TERMINAL_PROMPT", "GCM_INTERACTIVE", "LC_ALL"],
      created_at: "2026-12-03T21:00:00.000Z",
      started_at: "2026-12-03T21:00:00.010Z",
      retryable: false,
      log: {
        path: "/data/logs/jobs/job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6.log",
        bytes: 0,
        truncated: false,
      },
      ...overrides,
    };
  }

  const branches: GitBranchesResponse = {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    current: "main",
    locals: [
      {
        name: "main",
        upstream: "origin/main",
        ahead: 2,
        behind: 0,
        current: true,
      },
      { name: "feature", upstream: "origin/feature", ahead: 1, behind: 2, current: false },
    ],
    remotes: [
      { name: "origin/main", remote: "origin", branch: "main", ahead: 2, behind: 0 },
      { name: "origin/feature", remote: "origin", branch: "feature", ahead: 1, behind: 2 },
    ],
  };

  it("flattens local and remote-tracking rows with their drift", () => {
    const rows = branchRows(branches);
    expect(rows.map((row) => row.name)).toEqual([
      "main",
      "feature",
      "origin/main",
      "origin/feature",
    ]);
    expect(rows[0]!.label).toBe("main · current · origin/main · ↑2 · ↓0");
    expect(rows[2]!.label).toBe("origin/main (remote-tracking) ↑2 ↓0");
    expect(branchesSummary(branches)).toBe("2 local · 2 remote-tracking · main");
    expect(branchesSummary(null)).toBe("Loading branches…");
  });

  it("refuses a delete of the protected current branch and explains upstream rules", () => {
    const rows = branchRows(branches);
    expect(branchDeleteRefusal(rows[0]!)).toContain("protected");
    expect(branchDeleteRefusal(rows[1]!)).toBeNull();
    expect(branchDeleteRefusal(rows[2]!)).toBeNull();
    expect(branchUpstreamRefusal(rows[2]!)).toContain("remote-tracking branch");
    expect(branchUpstreamRefusal(rows[1]!)).toBeNull();
    expect(branchDialogTitle("create")).toBe("Create branch");
    expect(branchDialogTitle("delete")).toBe("Delete branch");
    expect(branchDialogTitle("unset-upstream")).toBe("Unset upstream");
  });

  it("describes a durable job's phase honestly, including interruption", () => {
    expect(remoteJobPhaseNote(job())).toBe("Job job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6 — running.");
    expect(remoteJobPhaseNote(job({ phase: "queued", cancel_requested: true }))).toContain(
      "cancelling",
    );
    expect(remoteJobPhaseNote(job({ phase: "interrupted" }))).toContain(
      "whether the remote changed is unknown",
    );
    expect(remoteJobPhaseNote(job({ phase: "cancelled" }))).toContain("unknown");
    expect(remoteJobPhaseNote(job({ phase: "failed", exit_code: 128 }))).toContain("exit 128");
    expect(remoteJobPhaseNote(job({ phase: "succeeded" }))).toContain("succeeded");
    expect(remoteJobPhaseNote(null)).toBe("");
    expect(remoteJobCancelGate(job()).enabled).toBe(true);
    expect(remoteJobCancelGate(job({ phase: "succeeded" })).enabled).toBe(false);
    expect(remoteJobRetryGate(job()).enabled).toBe(false);
    expect(remoteJobRetryGate(job({ phase: "failed" })).enabled).toBe(false);
    expect(remoteJobRetryGate(job({ phase: "failed", retryable: true })).enabled).toBe(true);
    expect(remoteJobRetryGate(job({ phase: "interrupted", retryable: true })).reason).toContain(
      "never retried",
    );
  });

  it("never dresses a missing outcome up as success", () => {
    expect(remoteJobResultNote(null)).toContain("still running");
    expect(
      remoteJobResultNote({
        settled: true,
        outcome: {
          workspace: "ws-1",
          operation: "fetch",
          remote: "origin",
          ahead: 0,
          behind: 0,
          up_to_date: true,
          updated: false,
          steps: [],
          steps_truncated: false,
          duration_ms: 12,
        },
      }),
    ).toContain("already up to date");
    expect(
      remoteJobResultNote({
        settled: true,
        refusal: { code: "git_auth_failed", message: "Authentication failed" },
      }),
    ).toContain("git_auth_failed");
    expect(remoteJobResultNote({ settled: true })).toContain("without claiming an outcome");
  });

  // ── tags, worktrees and submodules (gap phase) ─────────────────────────────────────────────

  it("labels local and remote tags and treats only local rows as deletable", () => {
    const tags: GitTagsResponse = {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      tags: [
        {
          name: "v0.1",
          target: "d".repeat(40),
          short: "ddddddd",
          date: "2026-11-30T11:41:42.000Z",
          annotated: false,
        },
        {
          name: "v0.2",
          target: "d".repeat(40),
          short: "ddddddd",
          date: "2026-12-02T11:41:42.000Z",
          annotated: true,
          subject: "release 0.2",
        },
      ],
      remote: "origin",
      remote_tags: [{ remote: "origin", name: "v0.2", target: "d".repeat(40), annotated: true }],
      remote_truncated: false,
    };
    const rows = tagRows(tags);
    expect(rows).toHaveLength(3);
    expect(rows[0]?.label).toContain("lightweight");
    expect(rows[1]?.label).toContain("annotated");
    const remote = rows[2];
    expect(remote?.remote).toBe("origin");
    expect(remote?.date).toBeNull();
    expect(tagDeleteRefusal(remote!)).toContain("never deleted");
    expect(tagDeleteRefusal(rows[0]!)).toBeNull();
    expect(tagSummary(tags)).toContain("2 local tags");
    expect(tagSummary(tags)).toContain("1 on origin");
    expect(tagCreateNote({ tag: { name: "v0.3" }, annotated: true })).toContain("annotated");
    expect(tagNameError("v0.3")).toBeNull();
    expect(tagNameError("-bad")).toContain("'-'");
    expect(tagNameError("bad..name")).toContain("..");
  });

  it("gates worktree removal on the typed current/main/locked/prunable cases", () => {
    const response: GitWorktreesResponse = {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      root: "C:/data/worktrees/ws-1",
      worktrees: [
        {
          path: "C:/work/proj",
          head: "d".repeat(40),
          short: "ddddddd",
          branch: "main",
          detached: false,
          bare: false,
          locked: false,
          prunable: false,
          main: true,
          current: true,
        },
        {
          path: "C:/data/worktrees/ws-1/feature",
          head: "e".repeat(40),
          short: "eeeeeee",
          branch: "feature",
          detached: false,
          bare: false,
          locked: true,
          lock_reason: "testing",
          prunable: false,
          main: false,
          current: false,
        },
      ],
    };
    const rows = worktreeRows(response);
    expect(rows).toHaveLength(2);
    expect(worktreeRemoveGate(rows[0]!).enabled).toBe(false);
    expect(worktreeRemoveGate(rows[0]!).reason).toContain("open in that worktree");
    expect(worktreeRemoveGate(rows[1]!).reason).toContain("locked");
    expect(worktreeSummary(response)).toContain("2 worktrees");
    expect(worktreeAddGate("", true).enabled).toBe(false);
    expect(worktreeAddGate("feature/new", true).enabled).toBe(true);
    expect(worktreeAddGate("bad..name", true).enabled).toBe(false);
    expect(worktreeActionResultNote("prune", "")).toContain("Nothing to prune");
  });

  it("explains the submodule unavailable state and the bounded action output", () => {
    const unavailable: GitSubmodulesResponse = {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      available: false,
      submodules: [],
    };
    expect(submodulesSummary(unavailable)).toContain("no .gitmodules");
    expect(submoduleActionGate(unavailable).enabled).toBe(false);
    const ready: GitSubmodulesResponse = {
      ...unavailable,
      available: true,
      submodules: [
        {
          path: "vendor/thing",
          url: "https://example.test/org/thing.git",
          pin: "0".repeat(40),
          short: "0000000",
          commit: "1".repeat(40),
          dirty: true,
          state: "modified",
          branch: "main",
        },
      ],
    };
    expect(submoduleActionGate(ready).enabled).toBe(true);
    expect(submodulesSummary(ready)).toContain("1 submodule");
    expect(submoduleRows(ready)[0]?.label).toContain("dirty");
    expect(submoduleStateLabel("modified")).toContain("modified");
    // Schema revision 45: the action is a durable job; the note names the job and its phase, and
    // a settled failure/interruption/cancellation never reads as success.
    const job: JobView = {
      id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      kind: "git",
      label: "git submodule update --init --checkout",
      phase: "running",
      cancel_requested: false,
      argv: ["git", "submodule", "update", "--init", "--checkout"],
      argv_redacted: false,
      cwd: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      env_names: ["GIT_TERMINAL_PROMPT"],
      created_at: "2026-12-03T21:00:00.000Z",
      started_at: "2026-12-03T21:00:00.010Z",
      retryable: false,
      log: {
        path: "/data/logs/jobs/job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6.log",
        bytes: 0,
        truncated: false,
      },
    };
    expect(submoduleJobStartedNote("update", job)).toContain("submodule update");
    expect(submoduleJobStartedNote("update", job)).toContain("job-0192");
    expect(submoduleJobTerminal(job)).toBe(false);
    expect(submoduleJobTerminal({ phase: "succeeded" })).toBe(true);
    expect(submoduleJobResultNote({ ...job, phase: "succeeded", exit_code: 0 })).toContain(
      "succeeded",
    );
    expect(submoduleJobResultNote({ ...job, phase: "cancelled" })).toContain("cancelled");
    expect(submoduleJobResultNote({ ...job, phase: "cancelled" })).toContain("current state");
    const failed = submoduleJobResultNote({
      ...job,
      phase: "failed",
      exit_code: 1,
      error: "submodule update: failed",
    });
    expect(failed).toContain("failed");
    expect(failed).toContain("exit 1");
    expect(failed).toContain("current state");
    expect(submoduleJobResultNote({ ...job, phase: "interrupted" })).toContain("unknown");
  });

  it("summarises the status-bar branch view and disables the current branch in the switch menu", () => {
    const view = branchStatusView(status());
    expect(view.branch).toBe("main");
    expect(view.label).toContain("main");
    expect(view.label).toContain("↑2");
    expect(view.label).toContain("↓1");
    expect(view.label).toContain("●6");
    expect(view.detail).toContain("tracking origin/main");
    const detached = branchStatusView({ ...status(), branch: undefined, clean: true });
    expect(detached.branch).toBeNull();
    expect(detached.label).toContain("detached HEAD");
    expect(branchStatusView(null).label).toContain("no repository");
    const branches: GitBranchesResponse = {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      current: "main",
      locals: [
        { name: "feature", upstream: undefined, ahead: 0, behind: 0, current: false },
        { name: "main", upstream: "origin/main", ahead: 0, behind: 0, current: true },
      ],
      remotes: [],
    };
    const rows = switchableBranchRows(branches);
    expect(rows).toHaveLength(2);
    expect(branchSwitchRefusal(rows.find((row) => row.current)!)).toContain("already checked out");
    expect(branchSwitchRefusal(rows.find((row) => !row.current)!)).toBeNull();
  });
});

describe("merge-conflict editor view-model (gap phase merge-conflict editor)", () => {
  const WORKTREE_TEXT =
    "pub fn a() {}\n<<<<<<< HEAD\npub fn ours() {}\n=======\npub fn theirs() {}\n>>>>>>> feature\n";

  type Side = NonNullable<GitConflictDataResponse["ours"]>;

  function side(overrides: Partial<Side> = {}): Side {
    return {
      stage: 2,
      mode: "100644",
      oid: "b".repeat(40),
      bytes: 17,
      text: "pub fn ours() {}\n",
      readable: true,
      binary: false,
      digest: DIGEST,
      target: undefined,
      ...overrides,
    };
  }

  function listing(): GitConflictsResponse {
    return {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      operation: "merge",
      truncated: false,
      files: [
        { path: "src/lib.rs", code: "both_modified", kind: "text", worktree_present: true },
        { path: "assets/logo.bin", code: "both_added", kind: "symlink", worktree_present: true },
      ],
    };
  }

  function data(): GitConflictDataResponse {
    return {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      path: "src/lib.rs",
      code: "both_modified",
      kind: "text",
      operation: "merge",
      base: side({ stage: 1, oid: "a".repeat(40), bytes: 14, text: "pub fn a() {}\n" }),
      ours: side(),
      theirs: side({
        stage: 3,
        oid: "c".repeat(40),
        bytes: 19,
        text: "pub fn theirs() {}\n",
      }),
      worktree: {
        bytes: WORKTREE_TEXT.length,
        sha256: "d".repeat(64),
        text: WORKTREE_TEXT,
        readable: true,
        binary: false,
        bom: false,
        eol: "lf",
        trailing_newline: true,
        has_markers: true,
      },
      regions: [
        {
          index: 0,
          start: 14,
          end: 14 + 13 + 17 + 8 + 19 + 16,
          start_line: 2,
          end_line: 6,
          ours_text: "pub fn ours() {}\n",
          theirs_text: "pub fn theirs() {}\n",
        },
      ],
      marker_size: 7,
    };
  }

  function binaryData(): GitConflictDataResponse {
    return {
      ...data(),
      code: "both_modified",
      regions: [],
      base: side({ stage: 1, binary: true, readable: false, text: "", bytes: 4, digest: DIGEST }),
      ours: side({ stage: 2, binary: true, readable: false, text: "", bytes: 4, digest: DIGEST }),
      theirs: side({
        stage: 3,
        binary: true,
        readable: false,
        text: "",
        bytes: 4,
        digest: DIGEST,
      }),
      worktree: {
        bytes: 4,
        sha256: "d".repeat(64),
        text: "",
        readable: false,
        binary: true,
        bom: false,
        eol: "lf",
        trailing_newline: false,
        has_markers: false,
      },
      note: "the work-tree copy is binary (NUL bytes or invalid UTF-8); its text is never decoded",
    };
  }

  function symlinkData(): GitConflictDataResponse {
    return {
      ...data(),
      code: "both_modified",
      kind: "symlink",
      regions: [],
      base: side({ stage: 1, mode: "120000", target: "target-base", text: "", bytes: 11 }),
      ours: side({ stage: 2, mode: "120000", target: "target-ours", text: "", bytes: 11 }),
      theirs: side({
        stage: 3,
        mode: "120000",
        target: "target-theirs",
        text: "",
        bytes: 13,
      }),
      worktree: undefined,
      note: "the work-tree copy of a symbolic link is not read (the link is never dereferenced)",
    };
  }

  function deleteModifyData(): GitConflictDataResponse {
    return {
      ...data(),
      code: "deleted_by_us",
      ours: undefined,
      base: side({ stage: 1 }),
      theirs: side({ stage: 3, text: "pub fn theirs() {}\n" }),
      regions: [],
      worktree: {
        bytes: 19,
        sha256: "d".repeat(64),
        text: "pub fn theirs() {}\n",
        readable: true,
        binary: false,
        bom: false,
        eol: "lf",
        trailing_newline: true,
        has_markers: false,
      },
    };
  }

  it("labels codes, kinds, operations and refusal reasons", () => {
    expect(conflictCodeLabel("both_modified")).toBe("both modified");
    expect(conflictCodeLabel("deleted_by_us")).toBe("deleted by us");
    expect(conflictCodeLabel("unknown")).toContain("unrecognised");
    expect(conflictKindLabel("symlink")).toBe("symlink");
    expect(conflictOperationLabel("cherry_pick")).toBe("cherry-pick");
    expect(conflictOperationLabel("am")).toBe("git am");
    expect(conflictOperationPhrase("am")).toBe("git am");
    expect(conflictOperationPhrase("merge")).toBe("the merge");
    expect(conflictAbortLabel("rebase")).toBe("Abort rebase");
    expect(conflictEditableRefusal({ kind: "text", worktreePresent: true })).toBeNull();
    expect(conflictEditableRefusal({ kind: "symlink", worktreePresent: true })).toBeNull();
    expect(conflictEditableRefusal({ kind: "unknown", worktreePresent: true })).toContain(
      "unrecognised",
    );
    expect(conflictTextEditable(data())).toBe(true);
    expect(conflictTextEditable(symlinkData())).toBe(false);
    expect(conflictTextRefusal(symlinkData())).toContain("no editable text");
    expect(conflictTextRefusal(binaryData())).toContain("binary");
    expect(conflictTextRefusal({ ...data(), worktree: undefined })).toContain("missing");
  });

  it("builds rows and summaries, and refuses to continue while files remain", () => {
    const rows = conflictRows(listing());
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ key: "src/lib.rs", editable: true, refusal: null });
    expect(rows[1]?.editable).toBe(true);
    expect(rows[1]?.refusal).toBeNull();
    expect(conflictSummary(listing())).toContain("2 conflicted files");
    expect(conflictSummary(listing())).toContain("merge in progress");
    expect(conflictSummary(null)).toContain("Loading");
    expect(conflictSummary({ ...listing(), files: [] })).toContain("no conflicted files remain");
    expect(conflictSummary({ ...listing(), operation: undefined })).toContain("No merge");
    expect(conflictSummary({ ...listing(), operation: "am" })).toContain("git am in progress");
    expect(conflictContinueRefusal(listing())).toContain("2 conflicted files");
    expect(conflictContinueRefusal({ ...listing(), files: [] })).toBeNull();
    expect(conflictContinueRefusal({ ...listing(), operation: undefined })).toContain("No merge");
    expect(CONFLICT_NO_OPERATION).toContain("git am");
    expect(conflictRows(null)).toEqual([]);
  });

  it("offers whole-side actions with typed confirmations and honest notes", () => {
    const choices = conflictActionChoices(data());
    expect(choices.map((choice) => choice.action)).toEqual(["keep_ours", "keep_theirs", "delete"]);
    expect(choices.every((choice) => choice.refusal === null)).toBe(true);
    expect(conflictActionRefusal(deleteModifyData(), "keep_ours")).toContain("no ours stage");
    expect(conflictActionRefusal(deleteModifyData(), "keep_theirs")).toBeNull();
    expect(conflictActionRefusal(deleteModifyData(), "delete")).toBeNull();

    const keep = conflictActionConfirmation(deleteModifyData(), "keep_theirs");
    expect(keep.title).toContain("Keep their version");
    expect(keep.body).toContain("No content is decoded");
    expect(keep.body).toContain("100644");
    expect(keep.body).toContain("17 B");
    expect(keep.confirm).toBe("Keep theirs");
    const remove = conflictActionConfirmation(data(), "delete");
    expect(remove.title).toContain("Delete src/lib.rs");
    expect(remove.body).toContain("git rm");
    expect(remove.confirm).toBe("Delete path");
    expect(conflictActionNote("src/lib.rs", "keep_ours", 0)).toContain(
      "no conflicted files remain",
    );
    expect(conflictActionNote("src/lib.rs", "keep_theirs", 2)).toContain("2 conflicted files");
    expect(conflictActionNote("src/lib.rs", "delete", 1)).toContain("Deleted src/lib.rs");
  });

  it("renders binary, symlink, submodule and unread sides without decoding them", () => {
    expect(conflictSidePaneText(binaryData(), "ours")).toContain("(binary:");
    expect(conflictSidePaneText(binaryData(), "ours")).toContain("sha256");
    expect(conflictSidePaneText(symlinkData(), "ours")).toBe("symbolic link → target-ours");
    expect(conflictSidePaneText(deleteModifyData(), "ours")).toBe("(no ours stage)");
    expect(conflictSidePaneText(deleteModifyData(), "base")).toContain("pub fn ours() {}");
    const unread = side({ readable: false, text: "", bytes: 2_000_000 });
    expect(conflictSidePaneText({ ...data(), ours: unread }, "ours")).toContain("(not read:");
    const submodule = side({ mode: "160000", oid: "e".repeat(40), text: "", bytes: 0 });
    expect(
      conflictSidePaneText({ ...data(), kind: "submodule", ours: submodule }, "ours"),
    ).toContain("submodule gitlink → eeeeeeeeeeee");
    expect(conflictSideMeta(symlinkData().ours)).toContain("symbolic link");
    expect(conflictSideMeta(deleteModifyData().theirs)).toContain("100644");
    expect(conflictSideMeta(deleteModifyData().theirs)).toContain(DIGEST.slice(0, 12));
    expect(conflictSideMeta(symlinkData().ours)).toContain("→ target-ours");
  });

  it("names a custom marker size and a fallback reason", () => {
    const custom = { ...data(), marker_size: 8, marker_attribute: "8" };
    expect(conflictMarkerNoteText(custom)).toContain(
      "conflict-marker-size=8 (8-character markers)",
    );
    const fallback = {
      ...data(),
      merge_attribute: "mydriver",
      marker_note: "the merge attribute `mydriver` left no conflict markers",
    };
    expect(conflictMarkerNoteText(fallback)).toContain("merge=mydriver");
    expect(conflictMarkerNoteText(fallback)).toContain("no conflict markers");
    expect(conflictMarkerNoteText(data())).toBeNull();
    expect(conflictMarkersRemain(WORKTREE_TEXT, 8)).toBe(false);
    expect(conflictMarkersRemain("<<<<<<<< HEAD\nours\n", 8)).toBe(true);
    expect(conflictSaveRefusal(custom, "<<<<<<<< HEAD\n")).toContain("8-character conflict marker");
    expect(conflictSaveRefusal(custom, "<<<<<<< HEAD\n")).toContain("conflict start marker");
    expect(conflictSaveRefusal(symlinkData(), "x\n")).toContain("no editable text");
    expect(conflictSaveRefusal(binaryData(), "x\n")).toContain("binary");
  });

  it("composes per-region choices at the engine's UTF-16 offsets and preserves the rest", () => {
    const regions = data().regions;
    const defaults = conflictChoicesDefault(regions);
    expect(defaults).toEqual([null]);
    expect(composeConflictResolution(WORKTREE_TEXT, regions, defaults)).toBe(WORKTREE_TEXT);
    expect(composeConflictResolution(WORKTREE_TEXT, regions, ["ours"])).toBe(
      "pub fn a() {}\npub fn ours() {}\n",
    );
    expect(composeConflictResolution(WORKTREE_TEXT, regions, ["theirs"])).toBe(
      "pub fn a() {}\npub fn theirs() {}\n",
    );
    expect(composeConflictResolution(WORKTREE_TEXT, regions, ["both"])).toBe(
      "pub fn a() {}\npub fn ours() {}\npub fn theirs() {}\n",
    );
    expect(conflictChoiceAvailable(regions[0]!, "base")).toBe(false);
    const withBase = {
      ...regions[0]!,
      base_text: "pub fn a() {}\n",
    };
    expect(conflictChoiceAvailable(withBase, "base")).toBe(true);
    expect(composeConflictResolution(WORKTREE_TEXT, [withBase], ["base"])).toBe(
      "pub fn a() {}\npub fn a() {}\n",
    );
    expect(conflictUnresolvedRegions(regions, [null])).toBe(1);
    expect(conflictUnresolvedRegions(regions, ["ours"])).toBe(0);
    // Offsets outside the text are not guessed: the original text comes back untouched.
    expect(
      composeConflictResolution(WORKTREE_TEXT, [{ ...regions[0]!, end: 9_999 }], ["ours"]),
    ).toBe(WORKTREE_TEXT);
  });

  it("guards the save on markers and states the resolved note", () => {
    expect(conflictMarkersRemain(WORKTREE_TEXT)).toBe(true);
    expect(conflictMarkersRemain("pub fn ours() {}\n")).toBe(false);
    expect(conflictSaveRefusal(data(), WORKTREE_TEXT)).toContain("conflict marker");
    expect(conflictSaveRefusal(data(), "pub fn ours() {}\n")).toBeNull();
    expect(conflictSaveRefusal(data(), "")).toContain("cannot be empty");
    expect(conflictSaveRefusal({ ...data(), worktree: undefined }, "pub fn ours() {}\n")).toContain(
      "missing",
    );
    expect(conflictResolvedNote("src/lib.rs", 1)).toContain("1 conflicted file remaining");
    expect(conflictResolvedNote("src/lib.rs", 0)).toContain("no conflicted files remain");
    expect(conflictSidePaneText(data(), "base")).toContain("pub fn a() {}");
    expect(conflictSidePaneText({ ...data(), base: undefined }, "base")).toContain("no base stage");
  });
});

// ── history operations (schema revision 43) ───────────────────────────────────────────────

function conflictListing(operation?: GitConflictsResponse["operation"]): GitConflictsResponse {
  return {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    ...(operation === undefined ? {} : { operation }),
    files: [],
    truncated: false,
  };
}

function operationResponse(overrides: Partial<GitOperationResponse> = {}): GitOperationResponse {
  return {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    kind: "merge",
    state: "completed",
    head: "a".repeat(40),
    conflicts: 0,
    summary: "Merge made by the 'ort' strategy.",
    duration_ms: 12,
    ...overrides,
  };
}

function revertResponse(overrides: Partial<GitRevertResponse> = {}): GitRevertResponse {
  return {
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    state: "completed",
    head: "e".repeat(40),
    conflicts: 0,
    summary: '[main eeeeeee] Revert "fix the header split"',
    duration_ms: 9,
    ...overrides,
  };
}

describe("the in-app history operations", () => {
  it("labels and validates the three start verbs", () => {
    expect(START_OPERATION_KINDS).toEqual(["merge", "rebase", "cherry_pick"]);
    expect(startOperationLabel("cherry_pick")).toBe("cherry-pick");
    expect(startOperationTitle("merge")).toContain("Merge");
    expect(startOperationButtonLabel("rebase")).toBe("Rebase…");
    expect(startOperationActionLabel("cherry_pick")).toBe("Start cherry-pick");

    // The engine validates the revision; this hint mirrors the same shape.
    expect(startOperationRefusal("origin/main")).toBeNull();
    expect(startOperationRefusal("v1.2.0")).toBeNull();
    expect(startOperationRefusal("HEAD~2")).toBeNull();
    expect(startOperationRefusal("")).toContain("Enter a branch");
    expect(startOperationRefusal("  ")).toContain("Enter a branch");
    expect(startOperationRefusal("-x")).toContain("starts with a letter");
    expect(startOperationRefusal("HEAD..main")).toContain("may not contain '..'");
    expect(startOperationRefusal("a b")).toContain("starts with a letter");
    expect(startOperationRefusal("HEAD:path")).toContain("starts with a letter");
    expect(startOperationRefusal("a".repeat(201))).toContain("200");
  });

  it("gates a start on the in-progress operation and the target", () => {
    expect(startOperationsRefusal(null)).toContain("Reading");
    expect(startOperationsRefusal(conflictListing())).toBeNull();
    expect(startOperationsRefusal(conflictListing("merge"))).toContain("A merge is in progress");
    expect(startOperationGate(null, "merge", "feature")).toEqual({
      enabled: false,
      reason: "Reading the in-progress operation…",
    });
    expect(startOperationGate(conflictListing("rebase"), "merge", "feature").enabled).toBe(false);
    expect(startOperationGate(conflictListing(), "merge", "").enabled).toBe(false);
    const ready = startOperationGate(conflictListing(), "merge", "feature");
    expect(ready.enabled).toBe(true);
    expect(ready.reason).toContain("git merge against feature");
    expect(ready.reason).toContain("never forced");
  });

  it("states a completed start with the new head and a conflict without claiming success", () => {
    const completed = operationResponse();
    const note = startOperationResultNote(completed);
    expect(note).toContain("Merge completed at aaaaaaa");
    expect(note).toContain("ort");
    expect(startOperationConflicted(completed)).toBe(false);

    const conflicted = operationResponse({
      state: "conflicted",
      head: undefined,
      in_progress: "merge",
      conflicts: 2,
      summary: "CONFLICT (content): Merge conflict in f.txt",
    });
    expect(startOperationConflicted(conflicted)).toBe(true);
    const conflictNote = startOperationResultNote(conflicted);
    expect(conflictNote).toContain("stopped on 2 conflicted files");
    expect(conflictNote).toContain("Merge surface");
    expect(conflictNote).not.toContain("completed");

    // A stop with no conflicted files is still an operation in progress, never a success.
    const stopped = operationResponse({
      state: "conflicted",
      head: undefined,
      in_progress: "cherry_pick",
      conflicts: 0,
      summary: "The previous cherry-pick is now empty",
    });
    const stoppedNote = startOperationResultNote(stopped);
    expect(stoppedNote).toContain("still in progress");
    expect(stoppedNote).toContain("no conflicted files");
  });

  it("gates a revert on the selected commit and the in-progress operation", () => {
    expect(revertGate(null, null).enabled).toBe(false);
    expect(revertGate(null, null).reason).toContain("Select a commit");
    expect(revertGate(null, "a".repeat(40)).enabled).toBe(false);
    expect(revertGate(conflictListing("revert"), "a".repeat(40)).enabled).toBe(false);
    const ready = revertGate(conflictListing(), "d".repeat(40));
    expect(ready.enabled).toBe(true);
    expect(ready.reason).toContain("ddddddd");
    expect(ready.reason).toContain("never rewritten");
    expect(revertConfirmTitle("ddddddd")).toBe("Revert commit ddddddd?");
    expect(revertConfirmBody("ddddddd")).toContain("original commit is kept");
  });

  it("states a completed revert with the new head and a conflicted one honestly", () => {
    const completed = revertResponse();
    expect(revertResultNote(completed)).toContain("Reverted as eeeeeee");
    expect(revertResultNote(completed)).toContain('Revert "fix the header split"');
    expect(revertConflicted(completed)).toBe(false);

    const conflicted = revertResponse({
      state: "conflicted",
      head: undefined,
      in_progress: "revert",
      conflicts: 1,
      summary: "could not revert ddddddd",
    });
    expect(revertConflicted(conflicted)).toBe(true);
    const note = revertResultNote(conflicted);
    expect(note).toContain("stopped on 1 conflicted file");
    expect(note).toContain("Merge surface");
    expect(note).not.toContain("Reverted as");

    const stopped = revertResponse({
      state: "conflicted",
      head: undefined,
      in_progress: "revert",
      conflicts: 0,
      summary: "could not revert ddddddd",
    });
    expect(revertResultNote(stopped)).toContain("still in progress");
  });

  it("labels a revert as a conflict operation", () => {
    expect(conflictOperationLabel("revert")).toBe("revert");
    expect(conflictOperationPhrase("revert")).toBe("the revert");
    expect(conflictAbortLabel("revert")).toBe("Abort revert");
  });
});
