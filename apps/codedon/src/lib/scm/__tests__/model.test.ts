/**
 * The SCM view-model's unit suite (phase B8.1).
 *
 * These are the rules the SCM panel paints and the keyboard obeys; the Playwright spec proves the
 * same rules through the real bundle. Fixtures are minimal wire-shaped objects (the generated
 * bindings are the source of truth; the casts keep the tests readable).
 */
import { describe, expect, it } from "vitest";

import type { GitBranchesResponse } from "../../api/generated/GitBranchesResponse";
import type { GitDiffResponse } from "../../api/generated/GitDiffResponse";
import type { GitHunkFileView } from "../../api/generated/GitHunkFileView";
import type { GitHunkView } from "../../api/generated/GitHunkView";
import type { GitHunksResponse } from "../../api/generated/GitHunksResponse";
import type { GitStatusResponse } from "../../api/generated/GitStatusResponse";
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
  resolveLineSelection,
  selectLineRange,
  selectWholeHunk,
  selectedLineCount,
  statusGlyph,
  toggleLineSelection,
  truncationNotes,
} from "../model";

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
